# 05 — Integration, Verification, and Operations

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Validate the entire enterprise identity, provisioning, and compliance lifecycle end to end, prove
multi-tenant isolation and concurrency safety, document deployment operations, and pass the
repository's full CI gate.

Depends on Steps [01](01-oidc-sso-and-domain-enforcement.md) through
[04](04-audit-export-and-siem-forwarding.md).

## Batch 05A — End-to-end and adversarial security suite

Add end-to-end tests covering realistic enterprise failure modes:

1. **Full employee lifecycle journey:**
   - Company configures OIDC SSO + verifies domain + enables `sso_only` -> SCIM provisions Alice
     and adds her to the Sales department -> Alice signs in via OIDC -> approves a workflow
     `decision.human` -> uses a Gmail vault connection in a run -> SCIM deactivates Alice ->
     Alice's session fails on next request, her active run cancels, her schedule hands over via
     `MemberWorkAtStake` -> every step appears in order in `organization_audit_events` and lands
     at the mock SIEM sink with zero secrets present.
2. **Adversarial cross-tenant & bypass checks:**
   - Password login attempt against an `sso_only` domain is rejected.
   - Company A's OIDC IdP or SCIM token cannot touch or read Company B's users, departments, or
     audit events.
   - Audit log rows cannot be mutated via SQL `UPDATE`; private personal-vault account names are
     withheld in company audit records when used by a non-owner guest/departed actor.
3. **Competing-claimants concurrency checks:**
   - Concurrent SCIM deactivation vs. active session/workflow admission.
   - Concurrent `AuditForwarderWorker` leases and cursor advancements.
   - Concurrent OIDC JWKS cache refresh under login burst.

## Batch 05B — Operator runbook, docs, and final full-suite gate

- Update `docs/authentication-operations.md` (OIDC admission limits, SCIM rate limits, break-glass
  owner recovery procedure) and `docs/deploy.md` (document only config keys actually read by
  `src/infra/config.rs`).
- Refresh Trail index (`trail build`) if needed and run `trail check`.
- Run the **final full verification suite** before declaring completion:
  ```sh
  cargo fmt --check
  git diff --check
  python3 scripts/check-integration-docs.py
  ./scripts/check.sh
  ```
  Record exact commands, results, and any unavailable environment prerequisites explicitly.
