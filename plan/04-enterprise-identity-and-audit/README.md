# 04 — Enterprise Identity & Compliance (OIDC SSO, SCIM 2.0, & SIEM Audit Log)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed implementation plan, 2026-12-06. Nothing in this plan is implemented.

Deliver the three enterprise security and compliance capabilities required to pass B2B security
reviews on self-hosted or hosted OpenBots deployments:

1. **Company-scoped OIDC Single Sign-On** (Okta, Microsoft Entra ID, Google Workspace, any
   standards-compliant OIDC IdP) with verified-domain routing and optional password-login disable.
2. **SCIM 2.0 Directory Provisioning** that creates, updates, and deactivates company members from
   the customer's IdP—immediately terminating sessions, cancelling unauthorized in-flight runs, and
   integrating with OpenBots' existing `MemberWorkAtStake` work-handover model so offboarding never
   silently drops customer threads or schedules.
3. **Unified Organization Audit Log & SIEM Forwarding** recording every human, agent, and system
   security-relevant action (`auth.*`, `sso.*`, `scim.*`, `tool.call`, `approval.decided`,
   `credential.used`, `credential.changed`, `workflow.*`, `member.*`) through one redacted,
   append-only choke point with bounded JSONL/CSV export and leased SIEM delivery.

### Architectural strategy: refactor existing auth/offboarding seams, add one central audit bus

Rather than bolting ad-hoc SSO routes onto Apple OAuth or scattering audit writes across handlers,
this plan builds on and refactors existing OpenBots subsystems:

- **Auth & Sessions:** Extracts shared OIDC/PKCE/nonce/JWKS verification from the existing OAuth
  login flow (`src/adapters/http/routes/apple_auth.rs`, `src/adapters/http/auth.rs`,
  `src/adapters/http/auth_admission.rs`, `src/application/session.rs`) so all login paths share the
  same admission rate limits, session-version revocation, and CSRF protections.
- **Membership & Offboarding:** Routes SCIM provisioning and deactivation through the existing
  company membership, root-department role (`membership_of`), principal retirement, and
  `MemberWorkAtStake` handover use cases rather than bypassing them with raw SQL.
- **Audit Choke Point:** Introduces one typed `AuditLogPort` (`src/application/audit/`) consumed
  directly by the core choke points (`AuthService`, `LocalIntegrationGateway`, `ActionService`,
  `DecisionService`, `MemberService`, `CredentialService`) so new features inherit auditing
  automatically and secrets can never reach audit rows.

```text
IdP (Okta / Entra / Google Workspace)
  ├── OIDC Auth Code + PKCE ──> auth_admission -> OidcLoginService -> Session (bound to sso_provider_id)
  └── SCIM 2.0 Bearer API   ──> ScimService -> Principal/Department sync
                                            -> On deactivate: revoke sessions + cancel runs + MemberWorkAtStake handover

Core choke points (Auth, Vault/Gateway, Workflow Actions, Decisions, Membership, SCIM)
  ──> AuditRecorder (typed AuditEvent + RedactionPolicy)
  ──> organization_audit_events (append-only, company_id-partitioned)
        ├── /api/.../audit-log/export (cursor-paginated JSONL/CSV + emits audit_log.exported)
        └── AuditForwarderWorker (leased, fenced, signed webhook / Splunk HEC / OTLP sink)
```

## Non-negotiable invariants

1. **Zero secret leakage in audit records.** `AuditEvent` enforces typed, allowlisted detail structs
   at compile time and runs every free-text field through `src/adapters/redaction.rs`. Tokens,
   passwords, API keys, and OAuth secrets never enter `organization_audit_events`.
2. **SSO domain enforcement is server-side and atomic.** When a company enables `sso_only`, password
   login and password-reset flows for members whose verified email domain belongs to that company
   are refused before credential verification—except for an explicitly designated, audited
   break-glass Owner recovery path (disabled when IdP lockout protection is not needed).
3. **SCIM deactivation is immediate and fail-closed.** Deactivating a user via SCIM revokes active
   HTTP sessions immediately (bumping session security stamp), blocks new run/decision admissions
   for that principal, cancels active runs owned solely by that user where policy requires, and
   surfaces any active schedules/assigned work through `MemberWorkAtStake` handover to the
   department lead or company owner.
4. **Cross-tenant identity isolation.** An OIDC issuer or SCIM bearer token is strictly pinned to
   one `company_id`. One company's IdP or SCIM token can never modify, read, or authenticate into a
   foreign company, even if the user shares an email address across companies.
5. **Append-only audit integrity.** Application DB queries never `UPDATE` or `DELETE` individual
   audit rows; only the scheduled retention reaper deletes rows older than the company's configured
   retention window, and every manual export emits an `audit_log.exported` record.

## Implementation order

| Step | Deliverable | Depends on |
| --- | --- | --- |
| [01 — OIDC SSO and domain enforcement](01-oidc-sso-and-domain-enforcement.md) | Reusable OIDC/JWKS/PKCE engine, company SSO config & verified domains, `sso_only` password enforcement, session revocation | Existing auth & session stack (`src/adapters/http/auth*.rs`) |
| [02 — SCIM 2.0 directory provisioning and handover](02-scim-2-directory-provisioning-and-handover.md) | Company-scoped SCIM 2.0 `/Users` & `/Groups` endpoints, principal/department sync, immediate session/run revocation + `MemberWorkAtStake` handover | 01 |
| [03 — Unified organization audit log](03-unified-organization-audit-log.md) | Append-only `organization_audit_events` schema, typed `AuditEvent` taxonomy, redaction choke point, instrumentation of core services, `/ui/audit-log` viewer | Existing services (`ActionService`, `LocalIntegrationGateway`, `AuthService`) |
| [04 — Audit export and SIEM forwarding](04-audit-export-and-siem-forwarding.md) | Streaming/cursor JSONL & CSV export, `AuditForwarderWorker` with fenced leasing, signed webhook / Splunk HEC / OTLP sinks, dead-letter diagnostics | 03 |
| [05 — Integration, verification, and operations](05-integration-verification-and-operations.md) | Adversarial OIDC/SCIM/cross-tenant proofs, competing-claimant SCIM + SIEM races, operator runbook, final full CI gate | 01–04 |

## Verification contract

Every batch specifies focused unit and PostgreSQL-backed tests (including competing-claimant
concurrency tests for SCIM deactivation vs. in-flight runs and SIEM forwarder leases). Run focused
tests per batch during implementation and run the full CI suite (`./scripts/check.sh`) once in
Step 05.
