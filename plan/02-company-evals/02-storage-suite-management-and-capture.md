# 02 — Storage, suite management, and capture

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on 01. Add durable, tenant-qualified PostgreSQL persistence for company eval suites,
immutable revisions, run manifests, attempts, and grading evidence (M1), plus bounded authoring
and safe redacted capture of cases from real production runs, threads, or rooms (M3).

## Batch 02A — Tenant-qualified persistence and authorization (M1)

Persist suites, immutable revisions, cases, frozen subject snapshot references, run manifests,
attempts, trace summaries, and grading evidence under explicit `production` `company_id`
ownership:

- Edit the init schema directly, migrate a fresh disposable PostgreSQL database, and regenerate
  `.sqlx` offline metadata. No compatibility readers or backfills.
- Enforce composite tenant foreign keys `(company_id, ...)` tying suites, revisions, cases, runs,
  attempts, and results to the same production company, and validating that any referenced
  `eval_sandbox` has that company as its source.
- Derive actor and company from trusted session or job authority only.
- **Who may use evals:** the same people who hold sandbox authority on the company (owner or
  root admin, per
  [01-eval-sandbox-companies/01B](../01-eval-sandbox-companies/01-sandbox-company-model-and-authority.md)),
  checked in application use cases for every read, write, run admission, cancellation, and
  deletion. No new privilege is introduced.
- **Access-level ceiling:** a suite or run is at least as restricted as every included case,
  snapshotted knowledge document, and recorded outcome; adding a lower-classification case never
  lowers it.
- Authorization and database errors propagate explicitly; never convert them into empty lists,
  missing suites, or successful deletes.
- Use optimistic revision checks for draft edits, immutable revision rows once reviewed, and
  idempotent run admission keys scoped to `(company_id, actor_id, admission_key)` (the same key
  with a different payload returns conflict).
- Retain compact run digests and verdict summaries after bulky traces expire; expired evidence is
  marked `unavailable`, never treated as a passing empty trace.
- Size-check any JSON stored in a bounded `jsonb` column as PostgreSQL renders it, not as compact
  JSON.

**Focused checks:** `eval_storage_`, `eval_authorization_`, and `eval_admission_` database-backed
tests: cross-company ID guessing and CRUD, access-level ceiling enforcement, a demoted admin
losing access, stale draft writes, and competing real writers/admitters racing on the same
revision or admission key.

## Batch 02B — Suite authoring and redacted case capture (M3)

Provide bounded suite and case management beside the company's Evals workspace (no separate
dataset service or labeling app):

- Structured-form authoring for cases, triggers, fixtures, and expected assertions/rubrics, with
  a validated read-only JSON view of a case for review. Bulk import/export is deferred.
- **Safe failure-to-case capture:** an authorized reviewer inspecting a failed production
  workflow run, desk thread, or room discussion may manually promote it into a draft case by
  choosing the triggering event, **redacting** sensitive or customer-identifying fields,
  supplying fixture stand-ins for external calls, and writing the expected outcome.
  - Never automatically ingest raw production customer messages, credential-bearing HTTP/MCP
    traces, or cross-company context into a suite.
  - A captured case's access level is at least that of the content it came from.
- Keep CI repository examples synthetic and sanitized; real company suites live in authorized
  PostgreSQL storage, never in git.

**Focused checks:** `eval_dataset_` tests for malformed or oversized cases, duplicate case IDs,
unknown fields, unsafe fixture references, and access-checked capture. A browser fixture verifies
escaping, CSRF, stale-write recovery, and accessible validation errors.

## Exit criteria

Authorized company members can author and review immutable suite revisions and capture redacted
cases from real failures, while foreign or under-privileged users cannot access cases, expected
answers, or runs even by ID.
