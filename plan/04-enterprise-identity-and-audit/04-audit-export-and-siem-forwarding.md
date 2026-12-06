# 04 — Audit Export and SIEM Forwarding

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Let security teams export bounded audit slices on demand (JSONL/CSV) and stream organization audit
events continuously to external SIEM platforms (signed HTTPS webhook, Splunk HEC, Datadog/OTLP JSON
logs) through a leased, resilient background worker.

Depends on [03 — Unified organization audit log](03-unified-organization-audit-log.md).

## Batch 04A — On-demand bounded audit export

Implement `src/application/audit/export.rs` and
`POST/GET /api/companies/{company_id}/audit-events/export`:

- **Streaming cursor export:** Streams matching `organization_audit_events` in keyset batches (e.g.,
  500 rows per batch, bounded max range/row cap per export request) as `application/x-ndjson`
  (JSONL) or `text/csv` (with CSV formula-injection neutralization for leading `=`, `+`, `-`, `@`).
- **Self-auditing:** Every export request records an `audit_log.exported` event capturing the
  requesting admin, format, filter bounds, and exported row count.
- **Retention policy reaper:** Configurable per-company retention window (default 365 days; minimum
  30 days) executed in bounded chunks (`DELETE ... LIMIT 1000`) by a scheduled maintenance task so
  table vacuum remains predictable.

**Focused checks:** `audit_export_` tests verifying cursor completeness with zero duplicate/skipped
rows across batch boundaries, CSV formula neutralization, `audit_log.exported` self-audit emission,
and foreign-tenant denial.

## Batch 04B — Leased `AuditForwarderWorker` and pluggable SIEM sinks

Create `src/application/audit/forwarder.rs` and `src/adapters/audit_sinks/`:

- **Schema (`company_audit_sinks` and `audit_sink_cursors`):**
  - `company_audit_sinks`: `(id, company_id, kind, endpoint_url, encrypted_auth_secret, signing_secret_encrypted, enabled, batch_size, last_error, consecutive_failures, circuit_open_until, created_at)`
  - `audit_sink_cursors`: tracks `(sink_id, last_forwarded_occurred_at, last_forwarded_event_id, lease_execution_id, lease_owner, lease_expires_at)` — cursor-based streaming avoids multiplying
    storage by duplicating every audit event into a second outbox table.
- **Pluggable `AuditSinkAdapter` trait (`src/adapters/audit_sinks/`):**
  - `SignedWebhookSink`: POSTs JSON batch signed with Standard Webhooks headers (`webhook-id`,
    `webhook-timestamp`, `webhook-signature` HMAC-SHA256).
  - `SplunkHecSink`: formats events in Splunk HTTP Event Collector JSON envelope with
    `Authorization: Splunk <token>`.
  - `OtlpJsonLogSink`: formats OTLP/HTTP JSON log records for Datadog, Elastic, Grafana Loki, and
    OpenTelemetry collectors.
  - All sinks build clients strictly through `src/adapters/guarded_http.rs` (SSRF protection +
    sandbox zero-egress wall from Plan 01).
- **Resilient `AuditForwarderWorker`:**
  - Claims due cursors with `ExecutionLease` fencing (`FOR UPDATE SKIP LOCKED`), reads up to
    `batch_size` events strictly after the cursor, delivers, and advances the cursor **only** if
    the execution fence still matches.
  - Exponential backoff + per-sink circuit breaker (`circuit_open_until`) so one customer's broken
    SIEM endpoint cannot slow down any other tenant's forwarding.
  - Exposes sink lag, failure counts, and a "Send test event" action on `/ui/audit-log`.

**Focused checks:** `audit_forwarder_` database-backed tests with local mock SIEM servers:
- Events deliver in strict order with valid HMAC signatures / HEC envelopes / OTLP payloads.
- Competing `AuditForwarderWorker` instances racing on the same sink cursor advance the cursor
  safely under lease fencing without skipping events.
- A failing sink trips its circuit breaker while a second company's sink continues delivering
  unimpeded.
- SSRF endpoint URLs (`http://127.0.0.1/...`, `http://169.254.169.254/...`) are refused.
