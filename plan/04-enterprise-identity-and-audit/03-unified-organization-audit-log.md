# 03 — Unified Organization Audit Log

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Establish a single, immutable, company-scoped **Organization Audit Log** that records every
security-, governance-, credential-, and workflow-action event across OpenBots with compile-time
zero-secret guarantees and an operator-friendly `/ui/audit-log` inspector.

Depends on existing core services (`AuthService`, `LocalIntegrationGateway`, `ActionService`,
`DecisionService`, `MemberService`, `CredentialService`) and `src/adapters/redaction.rs`.

## Batch 03A — Append-only schema, typed `AuditEvent` taxonomy, and redaction gate

Add `src/domain/entities/audit.rs`, `src/application/audit/mod.rs`, and
`src/adapters/persistence/audit/mod.rs`:

- **Schema (`organization_audit_events` in init schema):**
  - `(id, company_id, occurred_at, action, outcome, actor_kind, actor_id, actor_label, target_kind, target_id, target_label, run_id, correlation_id, channel_id, client_ip, user_agent, details_json)`
  - Indexed by `(company_id, occurred_at DESC, id DESC)` for keyset pagination, plus partial
    indexes on `(company_id, action, occurred_at DESC)` and `(company_id, run_id)` where `run_id`
    is not null.
  - Database trigger/constraint blocking `UPDATE` on `organization_audit_events` (append-only;
    retention deletion runs only under the dedicated retention reaper).
- **Closed, typed `AuditAction` & `AuditDetails` enum (no untyped `serde_json::Value` bags):**
  - Authentication & directory: `auth.sign_in`, `auth.sign_out`, `auth.password.changed`,
    `auth.session.revoked`, `sso.provider.changed`, `auth.account.deactivated`,
    `auth.account.reactivated`, `scim.token.changed`.
  - Governance & membership: `member.invited`, `member.role.changed`, `member.removed`,
    `department.policy.changed`, `blueprint.applied`.
  - Credentials & vault: `credential.created`, `credential.rotated`, `credential.deleted`,
    `credential.grant.changed`, `credential.used` (records `tool`, `connection_slug`,
    `destination_origin`, `run_id`—**never** secret values or authorization headers; uses withheld
    label form when a private personal vault item is used in a company run).
  - Agent & workflow actions: `tool.call`, `http.request`, `mcp.call`, `approval.requested`,
    `approval.decided`, `workflow.published`, `workflow.run.cancelled`, `audit_log.exported`.
- **Mandatory redaction choke point:** Every string field in `AuditDetails` is length-bounded and
  sanitized through `src/adapters/redaction.rs` before insert.

**Focused checks:** `audit_log_schema_` and `audit_redaction_` tests verifying append-only update
rejection, withheld personal-vault metadata formatting, and secret-redaction proofs.

## Batch 03B — Core service instrumentation and `/ui/audit-log` inspector

Wire `AuditLogPort` into the exact architectural choke points (never into individual HTTP handlers
where callers could bypass it):

- `AuthService` & `OidcLoginService` & `ScimService` (transactional with state changes where
  possible; auth failures recorded durably outside rolled-back transactions).
- `LocalIntegrationGateway` (every credential resolution/use emits `credential.used`; vault
  mutations emit `credential.*`).
- `ActionService` & `DecisionService` (every external action dispatch emits `tool.call` /
  `http.request` / `mcp.call`; every human/agent decision emits `approval.decided` with reviewer
  identity, run ID, and decision outcome).
- `CompanyManagement` / `DepartmentService` / `BlueprintApplyService`.
- **UI & API (`/ui/audit-log`, `GET /api/companies/{company_id}/audit-events`):**
  - Restricted strictly to company `owner` and root `admin` (returns `404` to plain members and
    outsiders, matching existing department administration rules).
  - Keyset pagination (`before_time`, `before_id`) with filters for `action`, `actor`, `outcome`,
    `run_id`, and time window, plus deep-links to the associated workflow run or decision page.

**Focused checks:** `audit_instrumentation_` database-backed tests verifying that login, credential
use, `decision.human` approval, blueprint apply, and SCIM deactivation all produce complete,
secret-free, company-scoped audit entries and that plain members receive `404`.
