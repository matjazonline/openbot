# 01 — Company policy and live user authority

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Start with the [common contract and checks](README.md). This phase establishes the one
authorization path that consent, reads, review and delivery will all use. There is no workflow
run in a desktop call. Never manufacture a manual trigger, workflow actor, agent or desk.

## A. Store the grant and the minimum evidence needed to authorize it

Use the single init migration. Check later ALTERs as well as CREATEs. Recommended relations
and invariants are below. Names are proposed. Use database checks for shape and ranges,
company-qualified joins and uniqueness for parentage, and transactional checks for mutable facts.

| Relation | Required fields and constraints |
| --- | --- |
| `external_mcp_policy` | One row per company, enabled, maximum `public.access_level`, revision, disable epoch, updated by/at. Missing row means disabled. |
| `external_mcp_grants` | UUID, company, user, person principal, root membership row ID, session ID and auth revision, registered client ID, canonical resource, immutable approved ceiling, policy epoch, scopes, optional chosen memory department, issued/expiry/revocation times and last use. Unique (company, id). |
| `external_mcp_events` | Server ID and time, company, actor and optional grant/operation IDs, action, stable outcome, optional effective and exposed levels, returned item count, server correlation ID. Include old/new policy values for changes. No payload columns. |

Use the existing session identity key `(id,user_id,auth_revision)`. An expired or deleted
session invalidates its grants. Store the original `department_members.id` as an incarnation
witness on the grant. Compare it to the live root row on every check. A leave and rejoin cannot
resurrect the old grant. Keep audit history independent of grant cleanup. Ensure grant,
session, department and account deletion never block existing lifecycle paths. Where an owner
can disappear, keep a historical ID and require a positive live join for authority. A missing
department must never turn a restricted target into a wildcard.

Use a closed scope enum matching the README table with canonical serialization and unique
entries. Make the database reject empty and unknown scope sets. Use the same typed scope
set for consent and token responses. Limit discovery to the scopes wired in each phase.
A department scope requires exactly one selected department. An absent scope grants nothing.
Index active grants by company and user, expired grants by expiry, events by company/time/id.
Cap active grants at 20 per user/company under the company lock. Purge expired authentication
artifacts and terminal grants in indexed batches of at most 200, and audit events after 90 days.
Reuse the managed cleanup pattern in `src/adapters/http/session_cleanup.rs`. Avoid unbounded
cascade work. Keep live delivery receipts independently of browser session deletion.

**Check A** — `external_mcp_schema_`. Exercise constraints, wrong-company references, a deleted
session, a replaced membership, competing last-slot grants and bounded cleanup. Inspect the
freshly migrated schema and regenerate SQLx metadata as described in the README.

## B. Implement one authorization decision

Use `src/adapters/persistence/company_level_authority.rs`. Its `start_with_accounts` locks
users in order and `lock_team` obtains the company, principal and root membership locks.
Check `membership.is_team()` and owner consistency as in `knowledge/mod.rs`. For two actors
lock both accounts up front and pass the other user into `lock_team`. Keep a single lock order
for every path touching the same rows. Resolve a token digest to **candidate IDs** before
acquiring locks. Re-read all conditions inside the transaction. Never lock a token or a work
item first and then wait on company authority. Use the existing statement and lock deadlines.

1. Establish live person membership and exact identity witnesses. Check the source
   `user_sessions` row for this user, session and revision, future expiry and no revocation.
   Match `users.auth_revision`. Hold a share lock on the session through the decision.
2. Check enabled company policy, matching disable epoch, live grant, registered client and
   resource. Lock policy then grant, then the presented token record when applicable. Reject
   missing, expired, used or revoked tokens. Grant validity is also required for background
   work, which uses the stored grant ID without depending on an expiring access token.
3. Require the exact action scope. Compute
   `effective = min(current member level, current company maximum, approved grant ceiling)`.
   Use `AccessLevel` throughout. A missing level or authority lookup error is a refusal.
4. Knowledge uses `knowledge/permissions.rs::load` and its `require_read`, preserving the
   manual library's owner/admin, ancestor, manager and scope-limit behavior. Keep the final
   access-level check even for `UnitSelection::All`. The optional unit filter only narrows.
5. For personal memory resolve `memory::person_principal_on(company,user)` and compare
   against the grant's person. For department memory require the selected live department
   in that company and a current `department_members` or `department_roles` row for this
   principal there. Reject archived units. Hold stable evidence for these checks through
   the decision, following existing organization mutation locks. Repeat them for proposals.
6. Return typed facts with private constructors. Give downstream code a target-specific
   authorization containing only the allowed owner or knowledge selection, level and
   correlation IDs. Derive fields from the authenticated grant. Never deserialize this
   value from a form, tool payload or MCP session identifier.

Use a short preflight before expensive work. Release locks before embedding or network I/O.
Then authorize again in a fresh transaction **before releasing results**, with the original
token and exact sources. Check the source identities, current visibility, returned maximum
level and any relevant namespace generation. Discard the whole prepared response on failure.
If changes invalidate only the original selection, ask for a fresh call. Record success and
last use in that transaction, commit, then send the bounded buffered response. This commit
is the authorization point. A later revocation cannot recall a response already authorized.
Track authorization refusals without echoing sensitive values. Use aggregated counters for
unidentified requests. Audit failure must prevent a successful release or mutation.

**Check B** — `external_mcp_authority_`. Table-test each term as the minimum, 0 and 9,
lowered and raised grants, missing identities, same user in two companies, owner below level,
role removal, archived unit, logout, password change, delete/rejoin and disable/re-enable.
Race revoke with final authorization using separate connections. Verify both commit orders.

## C. Wire the administrator policy

Add an External apps panel under company settings. Use the actual owner/admin check
`membership.administers_company()`, as in `workflow/authority.rs::authorize_company_admin_with_locks`.
A delegated root manager alone cannot set the policy. Require the verified browser session,
existing same-origin checks, current authority and an expected revision on POST. Refuse setting
a cap above the administrator's own level. Permit disabling independently of the stored cap.
Increment the epoch on disable, invalidating every old grant even after re-enable. Changing
the cap affects existing reads immediately, bounded forever by the original approved cap.

Show disabled state, meaning of level 0, current cap and the effect on already delivered data.
Preserve concurrent edits with a stale-form conflict. Write a policy event in the same transaction.
Add the app-state dependencies through `src/infra/setup.rs` and the protected UI router.

**Check C** — `external_mcp_policy_` through the full router. Include a root lead without
admin rights, stale revision, forged company, missing origin and two competing edits. Add
the panel to the browser checks in 02. Pass the common phase checks before moving on.
