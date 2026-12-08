# Plan coordination: 07-external-event-triggers

- Authority: /Users/mac02/dev/openbot/plan/07-external-event-triggers/COORDINATION.md
- Writer: Root/Author (conversation `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3`, `/Users/mac02/dev/openbot`)
- Revision: 6

## Plan-wide instructions
- **ET-PWI-001 / r1 (No backward compatibility):** Per `/Users/mac02/dev/openbot/AGENTS.md` and `plan/07-external-event-triggers/README.md`, do not add data backfills, dual reads/writes, legacy decoders, compatibility shims, or staged rollouts for existing data. Schema updates edit `migrations/20260817000000_init_schema.sql` directly and verify against a fresh disposable PostgreSQL database (`SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`). All six plan files are already registered in `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs`.
- **ET-PWI-002 / r1 (Preserve layer & boundary invariants):** Obey `scripts/transport-boundary-check.sh` and `scripts/integration-boundary.py` strictly: `src/domain/` and `src/application/` must never import `adapters::`, `sqlx`, `axum`, `lettre`, etc.; integration custody tables remain exclusive to `src/adapters/persistence/integrations/`.
- **ET-PWI-003 / r1 (Fail-closed security & secret custody):** Webhook signing secrets use `enc:v2` AES-256-GCM envelope encryption (`src/adapters/persistence/credentials/envelope.rs`) bound to `(company_id, trigger_id, slot)` AAD. Secrets are never exported in Blueprints, never re-rendered in HTML responses after initial creation/rotation, and never logged. Unsigned/invalid webhook requests fail closed before `InboundEventInbox` insert or leaking binding state.
- **ET-PWI-004 / r1 (Bounded work & zero-LLM unchanged polls):** Every external payload, filter rule, projection, seen-item cursor table, dedup key table, rate limit, and poll batch is explicitly bounded. Change-watchers run HTTP/MCP fetches and deterministic diffing at $0 LLM cost and admit runs only on detected change (or explicit `emit_on_no_change`).
- **ET-PWI-005 / r1 (Blueprint docs parity & UI/CSS hygiene):** Every new Blueprint document type/field must update `docs/blueprints.md` and `src/application/blueprint/docs_fields_tests.rs`. Phase 04 UI work must obey `src/adapters/http/pages/AGENTS.md` (no inline `<script>`, no daisyUI v4 `*-bordered` classes, "desk" instead of "channel" in UI copy, Tailwind/daisyUI classes compiled into `assets/app.css`).
- **ET-PWI-006 / r1 (Plan 01 & Plan 04 integration stance):** Neither `plan/01-eval-sandbox-companies` (sandbox company flag) nor `plan/04-enterprise-identity-and-audit` (enterprise SCIM/audit tables) is implemented yet on this branch. Live `run_as` member authority is enforced via OpenBots' existing membership/association authorization (`WorkflowAuthorization` + `management::authorize_association_on`), and sandbox-company / audit hooks are designed as clean, pluggable application traits/policies (defaulting to live execution / structured tracing + existing audit hooks, with explicit test doubles verifying sandbox blocking) without inventing unmerged schema columns from Plans 01/04.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths | Status |
| --- | --- | --- | --- | --- |
| `p01` | `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p01/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p01/docs/HANDOFF.md` | `accepted in phase` (`ET-P01-B1-R2` PASS, digest `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`) |
| `p02` | `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p02/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p02/docs/HANDOFF.md` | `accepted in phase` (`ET-P02-B1-R2` PASS, digest `d273becfc83b9f629a3a3b0741ece3744f4c98c32361841514b0e6d04b851c26`) |
| `p03` | `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p03/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p03/docs/HANDOFF.md` | `accepted in phase` (`ET-P03-B1-R2` PASS, digest `f2705930101b661d49a9fddefb72f467aae073d03b1b5772493308eb54d606bc`) |
| `p04` | `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p04/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p04/docs/HANDOFF.md` | `accepted in phase` (`ET-P04-B1-R1` PASS, digest `63a4fee075353cb013c13f3c5388fc1510bddab60637c05b96c62e7257f0ed4c`) |
| `p05` | `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p05/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p05/docs/HANDOFF.md` | `accepted in phase` (`ET-P05-B1-R2` PASS, digest `80cb37255bde6c6ccc8e9897de9203cd37e20fae8d2b321fbc68dfda2ca5f78e`) |

## Cross-phase notices
### 07ET-C001 / r1
- State: active
- Origin: `p01` (`ET-P01-B1-R2` PASS, digest `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`)
- Targets: `p02`, `p03`, `p04`, `p05`
- Instruction/change: Reuse Phase 01's accepted trigger spine and schema contracts: (1) `WorkflowTriggerKind`, `ExternalTriggerStatus`, `WebhookVerifierKind`, `ChangeWatchSourceKind`, `ChangeWatchDiffModeKind`, `TriggerSlug`, `TriggerConnectionSlug`, `TriggerOperationName`, `TriggerRefusalReason`, `WebhookTriggerId`, `WebhookDeliveryId`, `ChangeWatcherId`, `ChangeWatchPollId`, `TriggerSource::{Webhook, ChangeWatch}` (`src/domain/workflow/{trigger.rs,ids.rs,causality.rs}`); (2) `TriggerAdmissionService::admit_external`, `ExternalTriggerAdmissionStore`, `CompanyExecutionPolicy`, `ExternalTriggerAdmissionRequest`, `ExternalAdmissionOutcome`, and `AdmissionClaim::ExternalTrigger` (`src/application/workflow/trigger_admission.rs` + `src/adapters/persistence/workflow/{admission.rs,admission_source.rs,external_triggers.rs}`); (3) SQL tables `workflow_webhook_triggers`, `workflow_change_watchers`, and `workflow_external_trigger_firings` (with composite FKs excluding principal bindings, `enc:v2` secret CHECKs, backoff/lease state-machine CHECKs, and SQL `workflow_refusal_content_level` parity); (4) secret-free Blueprint portability (`webhooks` & `watchers` on `BindingSpec`, bounded `PlanNames` slug lookups, per-desk `authorize_desk_trigger` apply guard).
- Dependencies/order: Accepted Phase 01 artifact `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`; effective immediately for `p02`–`p05`.
- Evidence/review: `ET-P01-G1-R2-N1`, `ET-P01-B1-R2-N1`, `phases/p01/docs/logs/ET-P01-B1-R2.evidence.json`.
- Verification: `trigger_admission_spine_`, `trigger_schema_constraints_`, `blueprint_external_triggers_`, `blueprint_docs_fields_`, `sqlx prepare --check`, `source_modules`.
- Responses:
  - `p02`: acknowledged & verified (`ET-P02-B1-R2` PASS)
  - `p03`: acknowledged & verified (`ET-P03-B1-R2` PASS)
  - `p04`: acknowledged & verified (`ET-P04-B1-R1` PASS)
  - `p05`: acknowledged & verified (`ET-P05-B1-R2` PASS)

### 07ET-C002 / r1
- State: active
- Origin: `p02` (`ET-P02-B1-R2` PASS, digest `d273becfc83b9f629a3a3b0741ece3744f4c98c32361841514b0e6d04b851c26`)
- Targets: `p03`, `p04`, `p05`
- Instruction/change: Reuse Phase 02's landed inbound webhook runtime & security contracts: (1) SQL `public.valid_webhook_delivery_ignore_reason(text)` and `public.workflow_webhook_deliveries` (with `ON DELETE SET NULL (admitted_run_id)`, `ExecutionLease` state CHECKs, and `(company_id, trigger_id, idempotency_key)` deduplication); (2) `WebhookSecretSlot::{Primary, Secondary}` & `CredentialContext::workflow_webhook_trigger_secret(company_id, trigger_id, slot)` + dual nullable KEK rotation entries in `src/adapters/persistence/credential_rotation.rs`; (3) `WebhookDeliveryFence` & `ExternalAdmissionOutcome::LeaseLost` atomically fencing webhook deliveries inside `PostgresPersistence::admit` (`admission.rs`, `admission_refusal_claims.rs`, `trigger_admission.rs`); (4) `src/domain/workflow/webhook_filter.rs` (bounded JSON path extraction, filter evaluation, and input projection); (5) `WebhookSecretManager`, `WebhookIngressStore`, `WebhookDeliveryInbox`, `WebhookDeliveryQueue`, `WebhookTriggerWorker`, `WebhookIngressService`, `WebhookIngressRateLimiter`, `POST /hooks/{company_slug}/{endpoint_key}` mounted in `webhooks::router()` and wired in `WorkflowServices` + `WorkflowEngine::spawn`.
- Dependencies/order: Accepted Phase 02 artifact `d273becfc83b9f629a3a3b0741ece3744f4c98c32361841514b0e6d04b851c26`; effective immediately for `p03`–`p05`.
- Evidence/review: `ET-P02-G1-R2-N1`, `ET-P02-B1-R2-N1`, `phases/p02/docs/logs/ET-P02-B1-R2.evidence.json`.
- Verification: `webhook_trigger_verifier_`, `webhook_trigger_ingress_`, `webhook_trigger_worker_`, `trigger_admission_spine_`, `sqlx prepare --check`, `source_modules`.
- Responses:
  - `p03`: acknowledged & verified (`ET-P03-B1-R2` PASS)
  - `p04`: acknowledged & verified (`ET-P04-B1-R1` PASS)
  - `p05`: acknowledged & verified (`ET-P05-B1-R2` PASS)

### 07ET-C003 / r1
- State: active
- Origin: `p03` (`ET-P03-B1-R2` PASS, digest `f2705930101b661d49a9fddefb72f467aae073d03b1b5772493308eb54d606bc`)
- Targets: `p04`, `p05`
- Instruction/change: Reuse Phase 03's landed change-watcher runtime, diff engine, and telemetry contracts: (1) SQL `public.watch_seen_items` (with `watch_seen_items_lru_idx`) and `public.workflow_change_watch_polls` (`outcome IN ('baseline_seeded','no_change','changed','heartbeat','refused','config_error','transient_error','auth_error','auto_paused')`, `ON DELETE SET NULL (admitted_run_id)`, `workflow_change_watch_polls_history_idx`); (2) Pure domain `src/domain/workflow/change_watch.rs` (`WatchDiffConfig`, `WatchSeenItemStatus`, `ChangeEmitMode`, `WatchPollOutcome`, `parse_watch_diff_config`, `resolve_query_template`, `watcher_jitter_seconds`, explicit caps) and `src/application/workflow/change_diff.rs` (`canonical_json_digest`, `extract_collection_items`, `extract_cursor`, `diff_whole_snapshot`, `diff_item_collection`, strictly `<= 64 KiB` input builders); (3) `ChangeWatchSourceFetcher`, `ChangeWatchQueue` (including digest-guarded `mark_item_skipped`), `ChangeWatcherFence` + `ChangeWatcherSettlement::{BatchedCommit, PerItemDelta}` atomically settled in `PostgresPersistence::admit`, and `ChangeWatchWorker` spawned in `WorkflowEngine::spawn`; (4) `PostgresChangeWatchFetcher` (`src/adapters/workflow_change_watch.rs` + `src/adapters/persistence/workflow/change_watch_fetch.rs`), `guarded_http::send_authenticated_for_watcher` (1 MiB, status + `Retry-After`), `IntegrationError::UpstreamHttp`, and vault-custody-preserving `WatcherDispatchAuthority` (`PostgresVault::grant_metadata_on` + `department_members`/`principals` + active `workflow_bindings`).
- Dependencies/order: Accepted Phase 03 artifact `f2705930101b661d49a9fddefb72f467aae073d03b1b5772493308eb54d606bc`; effective immediately for `p04`–`p05`.
- Evidence/review: `ET-P03-G1-R2-N1`, `ET-P03-B1-R2-N1`, `phases/p03/docs/logs/ET-P03-B1-R2.evidence.json`.
- Verification: `change_diff_engine_`, `change_watch_worker_`, `webhook_trigger_worker_`, `trigger_admission_spine_`, `sqlx prepare --check`, `source_modules`.
- Responses:
  - `p04`: acknowledged & verified (`ET-P04-B1-R1` PASS)
  - `p05`: acknowledged & verified (`ET-P05-B1-R2` PASS)

### 07ET-C004 / r1
- State: active
- Origin: `p04` (`ET-P04-B1-R1` PASS, digest `63a4fee075353cb013c13f3c5388fc1510bddab60637c05b96c62e7257f0ed4c`)
- Targets: `p05`
- Instruction/change: Reuse Phase 04's landed authoring UI, dry-run, metrics, and `/ui/work` contracts and fold optional polish `ET-P04-B1-R1-S1`..`S3` into Phase 05: (1) `ExternalTriggersAdminStore` (`src/application/workflow/triggers_admin.rs`, `src/adapters/persistence/workflow/triggers_admin.rs`) & `WorkflowServices::{change_watch_fetcher, triggers_admin, dry_run_watcher}`; (2) `/ui/triggers*` & `/ui/schedules` unified HTMX workspace (`src/adapters/http/routes/ui_triggers.rs`, `src/adapters/http/pages/triggers.rs`, `TRIGGER_UI_PATHS`, per-unit RBAC returning `404`, `Cache-Control: no-store` one-time secret reveal, zero inline JS); (3) lease-free `PostgresChangeWatchFetcher::fetch_dry_run` (`WatcherFetchMode::DryRun`, `DryRunWatcherDispatchAuthority`, sandbox 0-HTTP wall) & webhook dry-run via `binding_rows::read_binding_at` + `selectable_version_on` + `validate_input`; (4) `change_watch_polls_total`, 34 `workflow_*` metrics gauges (`workflow_change_watch_lag_seconds`, `workflow_change_watchers_auto_paused`, `workflow_webhook_deliveries_dead_letter_last24h`), and `/ui/work` `AttentionSourceKind::TriggerPaused` + external `BindingRefusal`; (5) optional polish `S1` (`truncate_utf8` exact `<= 512B` byte cap + `redact_json` ordering/depth bound), `S2` (pre-parse payload/header byte caps in `ui_triggers::dry_run_webhook`), and `S3` (extended cross-unit manager 404 & watcher refusal `/ui/work` assertions).
- Dependencies/order: Accepted Phase 04 artifact `63a4fee075353cb013c13f3c5388fc1510bddab60637c05b96c62e7257f0ed4c`; effective immediately for `p05`.
- Evidence/review: `ET-P04-G1-R2-N1`, `ET-P04-B1-R1-N1`, `phases/p04/docs/logs/ET-P04-B1-R1.evidence.json`.
- Verification: `ui_triggers_authoring_`, `triggers_inspector_and_dry_run_`, `workflow_metrics_`, `change_watch_worker_`, `rendered_markup_carries_no_inline_javascript`, `source_modules`, `sqlx prepare --check`.
- Responses:
  - `p05`: acknowledged & verified (`ET-P05-B1-R2` PASS)
