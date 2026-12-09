# 01 — Unified Trigger Contracts and Admission Spine

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Refactor OpenBots' workflow trigger domain and admission logic so inbound messages, cron schedules,
signed webhooks, and change-watchers share one cohesive **Trigger Admission Spine** with uniform
authorization, rate limiting, refusal recording, and Blueprint portability.

Depends on `src/domain/workflow/trigger.rs`, `src/application/workflow/schedule_admission.rs`, and
`src/application/blueprint/`.

## Batch 01A — Trigger domain model and `TriggerAdmissionService`

Extend `src/domain/workflow/trigger.rs` and create `src/application/workflow/trigger_admission.rs`:

- **Unified trigger descriptor (`WorkflowTriggerKind`):**
  - `Message` (existing `direct`, `any`, `mentioned`, `mentioned_or_reply`)
  - `Schedule` (existing channel binding cadence)
  - `Webhook` (Step 02)
  - `ChangeWatch` (Step 03)
- **Extract shared `TriggerAdmissionService`:**
  - Consolidates the common pre-admission checks currently duplicated across message-intent and
    schedule admission:
    1. Binding exists, belongs to `company_id`, is enabled, and is not paused by
       `plan/builder-workflow` review guardrails.
    2. Target workflow version is active/runnable and `run_as` member still holds live authority
       in the department/company.
    3. Per-trigger sliding-window burst cap (e.g., max runs/minute) and per-company concurrency
       ceiling are within budget.
    4. Structured trigger input JSON validates against the target workflow's declared input schema.
    5. Refusals (`actor_inactive`, `binding_paused`, `rate_limited`, `schema_mismatch`,
       `budget_exceeded`) are recorded uniformly on the triggering occurrence/event without
       retrying permanently invalid admissions.
- **Keep existing message & schedule behavior identical:** Refactor `ScheduleMaterializerWorker`
  and `MessageAdmissionWorker` to delegate their final admission guard to
  `TriggerAdmissionService`.

**Focused checks:** `trigger_admission_spine_` database-backed tests plus existing
`schedule_refusal_` and `message_trigger_admission_matrix` tests passing unchanged.

## Batch 01B — Schema foundation and Blueprint portability

Extend `migrations/20260817000000_init_schema.sql` and `src/application/blueprint/`:

- Add `workflow_webhook_triggers` and `workflow_change_watchers` tables referencing
  `(company_id, workflow_binding_id)` via composite FKs, with status (`active`, `paused`,
  `error_backoff`), rate-limit settings, last-fired/last-refused telemetry, and bounded retention
  columns.
- Register both trigger definitions in `src/application/blueprint/` so Blueprint export/diff/apply
  carries trigger configuration (slug, verifier kind, filter rules, watch connection/operation,
  interval) while explicitly omitting encrypted webhook signing secrets (newly imported webhook
  triggers start `paused` until an operator mints a signing secret and activates them).

**Focused checks:** `trigger_schema_constraints_` and `blueprint_external_triggers_` database-backed
tests verifying composite-FK tenancy and secret-free Blueprint export/import.
