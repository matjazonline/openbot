# 01 — Sandbox company model and authority

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Introduce `company_kind` (`production`, `eval_sandbox`, `eval_attempt`), sandbox provenance, and
the identity model for people inside a sandbox into the domain, application ports, and PostgreSQL
init schema. Sandbox companies stay invisible to production company lists, billing/usage, and
foreign tenants, and authority to work in one is derived from the parent company on every request.

## Batch 01A — Schema, provenance, and visibility invariants

Extend `companies` in the init schema (no follow-up migration or backfill; regenerate `.sqlx`
against a fresh disposable database):

- `kind`: `production` | `eval_sandbox` | `eval_attempt` (default `production`).
- `source_company_id`: required whenever `kind <> 'production'`, null otherwise, and constrained
  to a `production` company (composite FK on `(id, kind)` or a trigger) so a sandbox can never
  chain onto another sandbox.
- `companies.user_id` stays NOT NULL. For a sandbox it is the operator who created it (01B), which
  is what `companies_root_owner_agreement` requires.
- Sandbox lifecycle table `sandbox_companies`, keyed by `company_id` with a composite FK enforcing
  a sandbox kind: `source_company_id`, `created_by_user_id`, `label`, `base_blueprint_digest`,
  `setup_snapshot_digest`, `access_level_ceiling`, `expires_at`, `locked_by_eval_run_id`
  (nullable), `status` (`creating`, `ready`, `deleting`), `created_at`, `updated_at`.
- **Reserved slugs.** A sandbox slug is generated under a reserved prefix (for example
  `sbx-<id>`, within the existing `companies_slug_format`), and ordinary company creation and
  rename refuse that prefix. A sandbox can never take or block a real company's slug.
- **Root unit slug.** `companies_root_owner_agreement` requires the root department's slug to
  equal the company slug, so a sandbox's root unit carries the sandbox slug, not production's.
  This is the one slug the clone rewrites; [03](03-full-company-cloning-and-stubs.md) rewrites it
  on the way in and [04](04-editing-promotion-and-teardown.md) rewrites it back for promotion.
  Desk addresses need no rewriting: endpoint keys are namespaced by company id.

Audit and update company-listing, switcher, lookup, and reporting queries:

- The normal company switcher (`list_accessible_companies`), default-company selection,
  invitations, and production usage/billing rollups return `kind = 'production'` only.
- User-level views that span companies (work lists, notification lists, run counts) never include
  rows from a sandbox company.
- `eval_sandbox` companies are listed only under their source company's Sandboxes endpoints.
- `eval_attempt` companies are never returned by an interactive endpoint; they are read only
  through authorized eval evidence queries.
- Direct URL access with a sandbox `company_id` is permitted only for `eval_sandbox`, only for a
  current operator (01B), and always renders the sandbox banner.

**Focused checks:** `sandbox_model_` and `sandbox_visibility_` database-backed tests: constraint
enforcement (no sandbox-of-sandbox, no missing source, reserved prefix refused for an ordinary
company), exclusion from production lists/invitations/billing and from cross-company user views,
refusal of `eval_attempt` interactive routes, and foreign-company isolation.

## Batch 01B — Identity, parent-derived authority, ceiling, and quotas

### Who is inside a sandbox

- **Operators** are the real people allowed to work in a sandbox. An operator is a `person`
  principal in the sandbox company tied to the real user.
  - The creating user becomes the sandbox's root owner at level 9, as the schema requires.
  - Any other user with sandbox authority (below) becomes a root admin operator on first entry.
  - Operators hold no other role or membership, are never written into a Clone Manifest or a
    promotion export, and exist only to give the normal UI an actor.
- **Stand-ins** represent every production human who is a member, role holder, reviewer,
  sponsor, or run-as identity in the cloned setup, including the operators' own production selves.
  - Add principal kind `standin` (`principals_kind_check`, `principals_shape_check`: no user, no
    agent), valid only in a sandbox company and enforced in the database.
  - A stand-in keeps the role assignments, department memberships, access level, and label of the
    person it stands for, and may be a member, role holder, and reviewer. It can never log in, be
    invited, own a company, or be a notification target.
  - `sandbox_standins` records, per stand-in, the production principal it stands for, so promotion
    can map it back. Its address is synthetic and non-routable (`<local>@sandbox.invalid`).
  - `PrincipalKind` is matched in about 55 places across 20 non-test files. Add the variant
    without wildcard arms so the compiler lists every site, and decide each one explicitly.
  - The one role a stand-in cannot hold is the root `owner`, which the schema ties to the
    company's owning user. The stand-in for production's owner holds everything else that person
    holds; the manifest records this difference.
- **Acting for a stand-in.** A decision, review, or reply owed by a stand-in is delivered only
  through the sandbox control operations in [02A](02-runtime-egress-and-worker-wall.md): an
  operator's explicit "decide as" action in an `eval_sandbox`, or a scripted decision in an
  `eval_attempt`. It is recorded as the stand-in's decision with the operator or eval run as the
  actor. No real user can act as, or be mistaken for, a stand-in.

### Authority

- **Sandbox authority** on a production company is: `membership_of(user, company)` returns role
  `owner` or `admin`. No new privilege is introduced.
- **One gate.** Authority inside a sandbox is derived, never stored: a user is an operator of
  sandbox S only while they hold sandbox authority on S's source company **and** their access
  level there is at least S's `access_level_ceiling`. Implement this as one SQL predicate used by
  `membership_of`, so that for an `eval_sandbox` it returns the operator's row only while the
  parent check passes, and for an `eval_attempt` it returns nothing.
- Every other resolver of company authority must go through that predicate. Enumerate them before
  editing (`trail grep "membership_of("`, `trail callers owned_company`, `trail callers
  require_management`, `any_unit_management_role`, `AdministrationPort::managed_units`) and record
  the list in the batch notes. `owned_company` compares `companies.user_id` directly today and
  must not admit a sandbox owner whose parent authority has gone.
- Operator rows left behind by a demoted or removed user grant nothing, because nothing reads
  them without the gate.
- Use cases, not HTTP handlers, apply the gate.

### Access-level ceiling

`access_level_ceiling` is at least the highest access level of anything cloned into the sandbox
(knowledge documents, fixtures, restricted setup). Nothing stored in a sandbox exceeds its
ceiling and no one below it enters, so an operator's level inside the sandbox grants nothing
beyond what they can already read on the parent.

### Quotas and TTLs (code-owned defaults)

- Per source company: 10 active `eval_sandbox`, 8 concurrent `eval_attempt`. A global active
  sandbox cap. Maximum TTL 7 days for `eval_sandbox`, 1 hour for `eval_attempt`.
- Enforce caps inside the creation transaction under a source-company lock so concurrent creators
  cannot exceed them.
- Deleting a production company tears down its sandboxes first, through the explicit teardown in
  [04](04-editing-promotion-and-teardown.md). Do not rely on a cascade from `companies`: the
  links from `channels` and `principals` do not cascade.

**Focused checks:** `sandbox_auth_`, `sandbox_identity_`, and `sandbox_quota_` database-backed
tests:

- a table-driven test that calls every enumerated authority resolver for a foreign user, a
  removed member, an admin demoted to member, and an admin below the ceiling, and gets the usual
  not-found from each;
- a stand-in cannot be created in a production company, cannot log in or be invited, and can hold
  a role and a review;
- a "decide as" by a non-operator is refused, and an accepted one is recorded with both
  identities;
- two concurrent creators racing at the last quota slot (only one succeeds).

## Exit criteria

`production`, `eval_sandbox`, and `eval_attempt` are distinct, database-enforced company kinds.
Sandbox companies never appear in production lists, billing, or foreign tenants; the people inside
one are operators and stand-ins with defined powers; and current authority on the parent company,
checked through one predicate, governs every read and write.
