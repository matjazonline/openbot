# 02 — SCIM 2.0 Directory Provisioning and Handover

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Implement a company-scoped **SCIM 2.0** server (`/scim/v2/{ServiceProviderConfig,Schemas,Users,Groups}`)
so Okta, Microsoft Entra ID, and Google Workspace automatically provision, update, and deactivate
users and department memberships—and safely trigger OpenBots' existing work-handover workflow on
offboarding.

Depends on [01 — OIDC SSO and domain enforcement](01-oidc-sso-and-domain-enforcement.md) and
existing company membership / `MemberWorkAtStake` offboarding logic.

## Batch 02A — SCIM tokens, protocol core, and `/Users` + `/Groups` sync

Create `src/application/scim/` and `src/adapters/http/routes/scim.rs`:

- **Company-scoped SCIM bearer credentials (`company_scim_tokens`):**
  - Owners/Root Admins mint, list (prefix + metadata only), and revoke SCIM bearer tokens per
    company. Stored as SHA-256 hash + salt (never plaintext); supports two active tokens during
    zero-downtime rotation.
  - Dedicated admission rate limiter (separate bucket from interactive login in `auth_admission.rs`)
    and strict request-body size limit (256 KiB).
- **SCIM 2.0 resource layer (RFC 7643 / RFC 7644):**
  - `GET /scim/v2/ServiceProviderConfig`, `/Schemas`, `/ResourceTypes`.
  - `Users` (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`):
    - Maps `externalId` + `userName` (normalized email) into a company-scoped `scim_user_links`
      table pointing to `users.id` and `principals.id`.
    - Idempotent `POST` (returns `409 Conflict` with `scimType: "uniqueness"` on duplicate
      `userName` per RFC 7644).
    - Supports `PATCH` operations (`replace`, `add`, `remove` for `active`, `name`, `emails`).
  - `Groups` (`GET`, `POST`, `PUT`, `PATCH`, `DELETE`):
    - Maps configured SCIM groups to OpenBots **Departments** (`scim_group_department_maps`) so
      IdP group assignments synchronize department membership through the existing department
      membership service (never granting `owner` via SCIM).

**Focused checks:** `scim_protocol_` database-backed tests verifying RFC 7644 filter/pagination
parsing, token rotation, cross-company token isolation, and department group sync.

## Batch 02B — Immediate deactivation, run cancellation, and `MemberWorkAtStake` handover

Refactor the existing member-removal / principal-retirement path so both interactive UI removal and
SCIM `active: false` / `DELETE /Users/{id}` share one atomic **Deactivation Pipeline**
(`src/application/use_cases/company/deactivation.rs`):

1. **Immediate access cutoff (single transaction):**
   - Marks the company membership inactive/suspended and bumps the user's session security stamp
     for sessions bound to that company's SSO provider (or revokes active sessions scoped to that
     company immediately).
   - Revokes channel/room turn admission eligibility (respecting the existing concurrency invariant:
     do not take channel gates inside retirement; enforce active-membership checks at admission and
     publication boundaries).
2. **In-flight workflow & work-at-stake handling:**
   - Queries `MemberWorkAtStake` (active schedules where `run_as` is the deactivated user, pending
     `decision.human` reviews where they are the sole reviewer, open assigned handoffs/threads,
     and active runs admitted as that user).
   - According to the company's configured `scim_offboarding_policy`:
     - **Cancel in-flight runs** admitted as the deactivated user (marking cancellation reason
       `actor_deactivated_by_directory`).
     - **Auto-reassign work at stake** to the company's configured fallback custodian (department
       lead -> parent department lead -> root company owner) and emit a high-priority Work List
       item (`/ui/work`) + audit event (`auth.account.deactivated`, actor `directory`) detailing
       every reassigned schedule, decision, and thread.
3. **Reactivation (`active: true`):**
   - Restores company membership cleanly without silently reclaiming previously reassigned
     ownership; emits `auth.account.reactivated`.

**Focused checks:** `scim_deactivation_` database-backed tests, including a **competing-claimants
test** racing a SCIM `active: false` PATCH against an in-flight workflow step / schedule admission
for that user, verifying that sessions end immediately, no post-deactivation step dispatches
external side effects, and `MemberWorkAtStake` items transfer atomically to the custodian.
