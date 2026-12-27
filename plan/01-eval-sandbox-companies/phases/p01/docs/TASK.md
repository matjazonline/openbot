# ESC p01 company model and authority

The user selected implement-astra-reviewed-2-3 for plan/01-eval-sandbox-companies and then instructed us to stop and write a handoff when p03 is complete. Execute p01, p02 and p03 sequentially. No authorization for p04, p05, commit, deployment or resetting a shared database.

## Session and artifact

- Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot on main. Start, review base and HEAD 07cccc9b0fe0cc02aa0cbacd9dddbc5e6ea9696d. Initial digest 21baac3fe13d22431acd4bc22644e3cbc879060bfe7cbe881ffa44c3c8a97897. Exact exclusions plan/01-eval-sandbox-companies/phases/p01/docs and plan/01-eval-sandbox-companies/COORDINATION.md. Preserve the six meeting-bot plan changes and one untracked lineage learning in logs/start-files.txt. Their contents remain included in the snapshot.
- Authoritative records /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/01-eval-sandbox-companies/phases/p01/docs. Coordination /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/01-eval-sandbox-companies/COORDINATION.md checked r2, pinned logs/coordination-r2.txt. No notices or requests. The first draft lacked authority metadata and was superseded before assignment.
- Root /root 01a2b1b0-7021-7aa0-a70b-0807b2ee14cc verified gpt-6.3-astra/high. Default compaction, threshold unknown. A /root/author requested gpt-6.2-sol/xhigh, B /root/reviewer requested gpt-6.3-astra/high at first gate. Independent contexts. A owns technical TASK sections, B owns review records, root owns status and HANDOFF.
- Sole active phase. Use disposable fixtures, serialized Cargo and PostgreSQL checks. Prepend /tmp/openbot-esc.ZHksuZgJ to PATH for the skill snapshot script because macOS realpath lacks GNU flags. No skill edits.

## Scope and gates

No earlier phase prerequisite. ESC-P01-B1 covers [01A and 01B](../../../01-sandbox-company-model-and-authority.md) under the [plan decisions](../../../README.md). Own the company, principal, authority, ceiling, quota and visibility contracts and their consumers, including the init migration, tests, SQLx and required documentation. Preserve all original exit criteria. No backward compatibility. Check the five sandbox test families listed in group 01 with discovery first and applicable path gates. Require architecture pass, implementation evidence, independent review and digest validation. Run repository full verification once at the p03 stopping point.

## Progress

Starting discovery. Nothing accepted or integrated. Next action is the decision gate before dependent edits.

## Pre-assignment update

External commit e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 included all seven existing files byte-for-byte, the draft coordination record and startup logs. Phase start stays 07cccc9b. Current HEAD and review base e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, digest cdd89901281fd21f20b84b2df2b06423a7f54d6fc9b58a2032a46f043de8d7a8. No implementation changes in that commit. Use coordination r2.

## ESC-P01-B1-D1 architecture decision

Review inputs are the original groups 01 and 05, the README, groups 02–04 for their adjoining
contracts, coordination r2, and base e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418. Architecture
review pending. All checks below remain unexercised at this gate.

### Company and lifecycle integrity

Use a typed `CompanyKind` discriminator and source CompanyId at the domain boundary. Carry both
through the existing `CompanyDb` and access projections. Use the existing init migration. A
production row defaults to production, has no source, and cannot use the case-normalized `sbx-`
prefix. Each other kind requires a source. Pin it to a production row with a composite FK and
make kind and source immutable. Generate the reserved slug from the new company UUID and keep
it through any rename workflow. The bootstrap root slug uses the same value. Ordinary company
creation and rename validate the reservation with the shared application validator as well as a
database CHECK. Ordinary create writes only production.

Give lifecycle its own child row keyed by company ID. Match its source and kind to the company
through a composite FK including the company ID, source and kind. A deferred reciprocal check
requires exactly one lifecycle for each sandbox company at commit. A production company cannot
carry lifecycle or stand-in rows. Keep status and expiry on lifecycle. Use `creating` and
`deleting` as inaccessible states and require `ready` and a live TTL for interactive access.
Base and setup digests may be absent until their respective operations succeed. Freeze and
promotion consume the provenance captured from those operations. Use a typed optional eval-run
ID for the future freeze lock, without an FK to an unimplemented eval schema.

Put creation, root bootstrap and lifecycle writes in one transaction. Refactor the root writer
to use a scoped structural membership read for its own new rows. Current `join_root_on` reads
`membership_of` between inserting the member and role, which cannot bootstrap a `creating`
company through the interactive gate. The structural read is internal to the write, separate
from authorization. Do not initialize a sandbox's attribution lifecycle, and keep it out of that
ledger's existing create/delete trigger. Root memory provisioning and external worker eligibility
have their own p02 wall. p01 exposes no public sandbox creation or execution.

### Current authority and first entry

Keep `membership_of` as the external SQL authority contract. Factor its root account/member/role
derivation into a private-in-use query function. Its public result is unchanged for production.
One sandbox eligibility predicate checks the target kind and lifecycle, resolves the production
source's live facts, and requires owner/admin with level at least the ceiling. Invoke it for both
sandbox operator entry and `membership_of`. `eval_attempt` returns no authenticated membership.
It accepts only the creator's owner membership or a non-creator root admin row once provisioned.
A fresh transaction sees parent demotion, removal and access-level reduction without writing or
invalidating the sandbox row. Owner-level 9 remains the root integrity fact. For other operators,
derive the returned effective level from the sandbox ceiling, already bounded by current source
authority. The ceiling covers copied content classifications including restricted setup, fixtures
and knowledge. Stored operator levels and cloned grants are identity metadata. They do not label
copied content. p03 must determine the content ceiling from the selected snapshot, recheck parent
read clearance under the creation fence and publish the ceiling and ready state together.

Provision a person with a root administrator role once on explicit entry using a shared
application/persistence path. The ordinary read and management use cases use this path for an
explicit target ID, including direct routes that enter through management persistence. Provisioning
is idempotent and transactional. The production/steady-state read avoids writes. First entry
locks the account before company locks, checks source eligibility under the source lock, then
locks the sandbox, checks lifecycle again and upserts only the operator's principal and root
membership/role. Operator bootstrap avoids ordinary invitation, delivery address and setup
membership side effects. Keep sandbox people at the root and their department roles to owner/admin.
Preflights and durable authenticated writes use the gated membership. Existing direct compares
on `companies.user_id` remain valid for structural maintenance but cannot serve as authenticated
sandbox authority. Where writes fence access transactionally, the eligibility recheck belongs at
that fence. Use the existing account-before-company ordering and bounded waits. Missing,
foreign, demoted, expired and non-interactive targets use the existing refusal/null semantics
for each API. Database failures propagate.

Here `owned_company` already delegates to `readable_company` and `company_access`.
`company.update_for_user`, `delete_company_with_cleanup` and storage-specific Resend operations
still compare IDs directly. Ordinary company-wide update/delete, invites/roster mutations that
grant real membership, Resend/integration credential changes, and deployment-operator company
detail are production-only. Scoped normal setup operations go through current membership or
unit management. System maintenance may use raw company records without conferring a user
role. Any production company with sandbox children fails deletion atomically in p01 via the
source FK. The p04 teardown must use the shared source lock and explicitly delete children
before production deletion. Cleanup and account lifecycle must distinguish internal retained
rows and current authority, and may not cascade past the explicit teardown.

### Stand-ins and review controls

Add an exhaustively handled `PrincipalKind::Standin` with no user, agent or historical account
and company-scoped provenance. A database guard binds it to a sandbox, and the mapping
records the sandbox and original production principal within the declared source. Map at most
one stand-in per source principal in a sandbox. Keep the original stable ID available for
promotion when a person is retired. A source must refer to a current person when first mapped.
Record a deterministic synthetic address in the mapping, ending in `@sandbox.invalid`.
Only the internal clone/control directory resolves that address. The normal person address,
linked-identity, invitation, participant claim, credential, notification and external routing
paths grant it no real identity. A dedicated owner/admin operator never substitutes for
the same user's stand-in when cloning.

Extend root/non-root member and role guards for the stand-in. The root `admin` role can be a
simulated stand-in role, still with a real same-root membership witness. The `owner` role retains
the existing real-person invariant. `heads_unit` and equivalent simulated role selection may
consider stand-ins, while every authenticated resolver still requires a current person account.
Ordinary review and comment/original decision guards keep requiring authenticated people. For
business reviewer configuration and decision roster snapshots, permit a same-company stand-in
using an explicit sandbox-only no-external-notice variant. Do not model this as a person who
opted out, or as a recipient with a synthetic user ID. Preserve production notification and
retirement witnesses. A stand-in can be a configured and recorded reviewer without an
interactive submission path. A separate control operation in p02 performs the real decision,
review or reply and persists the stand-in outcome plus current operator or eval-run actor.
Track this as a required p02 verification dependency. Review domain matches, SQL kind tests,
decision actor and reviewer columns, and explicit role/directory consumers before acceptance.

### Visibility and quota scopes

Production-only selection applies before ordering, paging and counting. Deliberately keep raw
ID lookup internal so later runtime/clone work can resolve sandbox metadata. Ordinary slug lookup
and the owned/accessible/administered/managed lists, invitation data and deployment operator
inventory use production scope. Scoped setup reads by explicit UUID use the membership gate and
do not add the sandbox to the ordinary switcher. Return only eligible `eval_sandbox` lifecycle
summaries for a source-scoped catalog, using the same parent operator condition for each row.
That catalog is the p04 workspace contract. Do not expose `eval_attempt` on any interactive
use case. For the existing scoped HTML paths that can render an eval sandbox, pass checked
company metadata to the shared layout and render a persistent, escaped Sandbox banner. Include
available parent, base digest and expiry, with later workspace/diff navigation owned by 04.
Keep existing HTMX fragment boundaries and do not claim a sandbox workspace, promotion or
execution is shipped in p01. Cross-company work, notifications and counters exclude sandbox rows.
Interactive scoped setup/runtime views, when relevant, use the authorized sandbox scope.
Production reporting and usage ledgers may neither register sandboxes nor sum their rows.

Creation limits are code-owned. Use 10 interactive and 8 attempt rows per source, 100 live or
teardown-pending sandbox companies globally, with maximum lifetimes of 7 days and 1 hour
respectively. Count staged and deleting rows until teardown removes them to bound physical
residency even when cleanup is delayed. Expiry cuts off entry immediately. Validate positive
lifetimes and maxima at admission against the transaction's wall-clock timestamp. Enforce
source limits under the source company write lock and global count under one dedicated
transaction-scoped advisory lock, acquired after the source lock and held until commit. Take
no other source lock while holding the global lock. A denial leaves no root or lifecycle
residue. The source FK also blocks concurrent source deletion from orphaning children. p03
reuses this transaction entry for reservation/instantiation. Renewal and teardown in p04
use the same source fence and TTL/status contract.

### Affected consumers

| Contract | Existing production paths and disposition | Focused checks |
| --- | --- | --- |
| Company discriminator, provenance and reserved slug | `CompanyWrite::normalize` and `CompanyPersistence` in use_cases/company.rs; `CompanyDb`, accessible SQL and root bootstrap in persistence/company.rs and company/root.rs; company entity literals, API/UI/sidebar and machine lookup callers; attribution lifecycle trigger at init schema 22559–22572; settings/rename direct writes | sandbox_model_ and sandbox_visibility_ families, all-target metadata and compile |
| Interactive authority | `readable_company`, `owned_company`, `managed_company`, `administered_company`, `require_management`, `operator_company`; `ManagementTarget` and `AdministrationPersistence::{management_role,managed_units,managed_unit_choices,default_resource_unit}`; `PostgresDepartments` delegates in administration.rs; Blueprint export/preview/apply/history, workflow definition and agent management, unit resources, managed departments; SQL `unit_management_role`, `any_unit_management_role`, `default_unit`, agent and workflow management functions share role derivation. Use the original SQL caller inventory in the discovery log to verify each branch and distinguish production-only callers | sandbox_auth_ negative matrix with permitted production and interactive controls |
| Root, principal and access fences | company/root.rs, company_invite.rs and company_level_authority.rs; participant and link-code paths; notification principal checks; workflow auth/knowledge/reviewer lock paths; skill and knowledge levels; account lifecycle and member retirement; raw owner and prior actor paths traced in discovery. Separate structural bootstrap/deletion from authenticated reads | sandbox_auth_ plus affected root, membership, reviewer and department regression checks |
| Stand-in identity | principal domain decoder and explicit matches; SQL `guard_department_principal_kind`, `guard_root_roles`, `heads_unit`, address guards, workflow reviewer rows and guards, approver/address/participant selectors, notification recipient fences; ordinary person route remains account-based | sandbox_identity_ against real tenant member/role/reviewer writes and normal user-identity paths |
| Lists, user rollups and direct scope | `list_accessible_by_user_id`, `list_by_user_id`, UI default and explicit load helpers, authority/onboarding/company switcher, company_invite list and acceptance, attention/work views, notification list/filter/detail/open, run counters, dashboard scoped/global data, model usage reports and attribution inventory/state; p02 owns external ingress/credential resolver eligibility | sandbox_visibility_ with production, both sandbox kinds and another tenant, actual scoped HTML and report/list assertions |
| Parent and bounded lifecycle | root bootstrap and `delete_company_with_cleanup`; source/kind composite FK; pending p02 wall, p03 create/ready and p04 renewal/deletion; snapshot and eval actor fields consumed in their owning phases | sandbox_quota_ concurrent source and global last-slot, caps, TTL and source-delete tests |

### Verification contracts

| Criterion | Production path and discriminating case | Decisive assertion | Planned check/status |
| --- | --- | --- | --- |
| 01A kinds, source, lifecycle, slug | Fresh schema, actual company create and rename, sandbox bootstrap; raw invalid FK/check writes and commit; wrong lifecycle source/kind, production reserved slug, source reassignment, missing lifecycle, attempted sandbox chain | All invalid writes fail at schema boundary. Valid sandbox read round-trips kind/source/lifecycle and its matching root slug; production still creates and renames outside prefix | sandbox_model_ pending |
| 01A visibility and operator URL | Seed both kinds, production and a foreign company plus identifiable activity. Use actual accessible/owned/default lists, invitation, dashboard/model report, user work/notifications and counters, sandbox catalog and scoped HTML routes | Ordinary list/report output and aggregates omit sandbox activity with a positive production control. Catalog lists only eligible interactive children under source. Operator direct URL renders banner, outsider and attempt receive ordinary missing response | sandbox_visibility_ pending |
| 01B current derivation | Table-driven calls to application owner/read/manage/admin/target/Blueprint paths and SQL role resolvers for a foreign user, a removed parent member, a demoted parent admin and a low-level admin. First entry repeated/concurrent for qualifying admin and valid creator control | Same missing response/null as missing company from each resolver after live parent change with sandbox operator rows still present. Successful first entry creates one person/root admin fact; attempted uses of owner-only and production-only surfaces fail with normal semantics | sandbox_auth_ pending |
| 01B stand-in powers | Create and reject through schema and use real role/reviewer and authenticated login/invitation paths. Produce a reviewer snapshot without notice artifact | Valid sandbox stand-in can hold a root membership and eligible role including simulated admin, and a business review seat. Invalid production placement, owner or account shape fail; no invitation/login/recipient, no ordinary authenticated decision | sandbox_identity_ pending |
| 01B dual-identity decision | Actual p02 control endpoint/use case delivers a waiting decision or reply for a stand-in. Bad operator, correct operator and eval authority tested against the actual durable decision | Non-operator produces no effect. Successful control changes the actual decision and records the stand-in and controlling actor; no mail target | Required at p02 under sandbox_identity_ plus control-family coverage, open dependency |
| 01B ceiling | Parent changes below and across ceiling. p03 clone selects/rejects protected records and publishes the maximum content level | An admin at threshold enters while an admin one lower cannot, and a previously eligible one loses access. No copied object exceeds the published ceiling | p01 sandbox_auth_ and p03 sandbox_clone_knowledge_, pending |
| 01B quotas and TTL | Separate connections compete through the creation transaction for actual last source slot and for last global slot across separate sources; over-bound lifetimes | Exactly one winner per race. Winner's root and lifecycle agree; refusal leaves no residue. Both kinds respect their own count/TTL, expiry blocks interactive access | sandbox_quota_ pending |

Discover before execution with `cargo test --locked --offline --lib sandbox_ -- --list` and
count each of the five p01 prefixes, then execute each under the session-owned PostgreSQL
fixture with the same runner filters and record counts, results and retained logs. Use
`own_database` where tests inspect global counts, claims, or complete tables. Run relevant
company/root, invitation, department/Blueprint authority, reviewer, notification, dashboard and
usage test targets after tracing the final changed branches. Run fresh init migration,
`SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets` and its --check equivalent with the
session DB, offline check, fmt, diff check, source_modules when adding files, and applicable
boundary checks. The final scope-wide gate at the p03 checkpoint uses `scripts/check.sh` and
the runnable required CI checks in group 05B. Report unavailable commands and any later-phase
criteria explicitly. No behavior checks have executed at D1.

Cross-phase publication requested to root for the lifecycle readiness/fence, source provenance,
typed selection boundary, stand-in directory and decision split. Pin the reviewed decision
and accepted p01 artifact before p02 depends on them.

## ESC-P01-B1 architecture review assignment

D1 retained under logs/ESC-P01-B1-D1.txt, SHA256 5928f3e35a0790d51e41b4210d894ca125f6de55487ff7ba4048fdc9019953a1. Coordination r3 checked and retained. Proposed ESC-C001 r1 for downstream receivers. No incoming changes. /root/author verified Sol 6.2/xhigh. Use the root-owned isolated PostgreSQL 18.7 fixture in HANDOFF. Review digest cdd89901281fd21f20b84b2df2b06423a7f54d6fc9b58a2032a46f043de8d7a8. Awaiting independent decision review.

## AR1 disposition

B /root/reviewer 01a2b1b8-26f7-7cd2-a2b2-df02ec65e889 confirmed gpt-6.3-astra/high. ESC-P01-B1-AR1 requires changes for F1 and F2. Both assigned to A for D2. Same artifact and coordination r3. No dependent edits.

## ESC-P01-B1-D2 architecture corrections

D2 extends the retained D1 decision for F1 and F2. Original requirements and base remain the
same. Coordination r3 has outbound proposed ESC-C001/r1 and no incoming notices.

### F1 — Content ceiling across the lifecycle

The creator remains a level-9 owner as a structural account fact, and keeps normal owner
management permissions while eligible on the source. Store and validate that level in the root
membership independently of usable content clearance. Add an effective content clearance to
the gated membership projection, bounded by the current sandbox ceiling for every operator
including the creator. Production keeps its current level. Existing owner agreement, team and
roster checks keep validating the structural level. Content checks use the effective clearance.
Propagate it through company access and participant/delivery reader levels, workflow
`actor_level_on` and thread reader levels, view visibility, knowledge permissions, and
`skill_reader_level` plus the skill create/edit/apply paths that use it or the workflow reader.
Keep access absence distinct from an authorized level zero. Writers with no interactive
account, including sandbox runtime and clone stages, derive their permitted content level
from the same lifecycle ceiling and existing scoped capability. They do not inherit the
structural owner's level.

Enforce a second, actor-independent invariant at persistence. Use one SQL ceiling check keyed
by the actual owning company and apply it at the INSERT and level/owner-changing UPDATE of
current persisted content or setup with a sensitivity classification. An explicit inventory
from the init schema covers skill revisions and folded/internal learnings, knowledge documents
and chunks, restricted HTTP/MCP setup, messages and relays, workflow/task/history/knowledge/
memory evidence and results, retained native MCP content, and learning sources/signals/receipts.
Resolve indirect ownership via existing tenant-consistent parent keys or verified parent
lookup, including library skills whose company is null and knowledge chunks that inherit
classification. Include persisted derived content levels and ceilings. Keep identity grant
levels, request authorization knobs and audit-only numeric facts outside the content label
guard. Validate at the row writer even when an authenticated preflight succeeds and when a
system producer has no caller account. A named database refusal maps to the existing
controlled application error, and failed transactions retain no version or file metadata.
Apply the cap to runtime level derivation before persistence so legitimate lower-level
sandbox work can complete under it. A new phase-owned sink containing leveled content must
inherit the same invariant or be unreachable from sandbox work.

A new lifecycle sets its candidate ceiling before it writes protected rows. While creating,
it can raise that ceiling inside the same transaction after checking the parent and selected
content. After publication the ceiling is fixed for that sandbox. This prevents a concurrent
write from exceeding a lowered ceiling and lets a ready sandbox accept ordinary writes at
or below its existing ceiling. No normal edit, renewal or runtime write raises it to bypass
the guard. p03 computes the maximum from the snapshot before writing. Its internal writes
and p02's runtime writes use the database fence. A high-clearance fixture or document that
would raise a ready sandbox's ceiling requires a freshly authorized clone/snapshot operation
with that ceiling. p04 renewal touches status/TTL only.

Regression path for F1 uses a production level-3 admin who creates a sandbox with ceiling 3.
Confirm the persisted owner is level 9, then use the real company skill create/revise use
case to submit a level-4 revision and assert the stored current revision and revision count
are unchanged. A level-3 write succeeds and the same scope in production honors its
existing clearance. Exercise the Blueprint skill writer via preview/apply and direct
PostgreSQL writes to show the invariant survives the shared writer and a system producer
without a person. Cover a knowledge replacement or cloned knowledge write and a derived
runtime content row at the database boundary. Verify a current qualifying admin also has
the same content cap, a demoted owner fails the authority check, and rerun production
skill, knowledge, and workflow level tests. These assertions extend sandbox_auth_,
sandbox_model_ and the p03 knowledge checks.

### F2 — Both tenant edges of stand-in provenance

Require the mapping to match its lifecycle's (sandbox company, source company) pair.
Validate the stand-in ID against (sandbox company ID, principal ID) and the original ID
against (source company ID, principal ID), in each case with tenant scope in the FK and
the required principal kind checked at insertion. Keep the original UUID immutable. If the
source is physically deleted, a nullable live-principal FK witness clears while the
original UUID remains for the missing-source disposition. A retired person may remain a
historical principal and cannot be resolved as a current person for promotion. Revalidating
or deleting a person cannot silently retarget an existing map.

The sandbox_identity_ database mapping matrix inserts a local stand-in linked to a current
person of its own production source and checks both IDs round-trip. Give each negative case
otherwise unmapped principals so uniqueness cannot mask the scope constraint. With a valid
local stand-in, insert a mapping with the declared local source but a real person belonging
to a different production company. Expect a source-principal composite FK failure. Next try
to change the declared source to match that foreign person. Expect the lifecycle/source FK
failure. Finally use an existing stand-in in a different sandbox, with a valid person of
the declared source. Expect the sandbox-principal composite FK failure. Check the original
valid row is present with its original IDs after the negative cases. These checks exercise
true referenced rows in both tenants and the constraints at write/commit, without relying
on endpoint checks. p04's authorized promotion later reports when that exact source
principal is no longer current.

Both findings are pending independent recheck and execution. Root may publish a successor
revision of the proposed outbound notice to carry the write ceiling fence to p02 and p03.
D2 including the provenance test refinement is retained in logs/ESC-P01-B1-D2-final.txt for AR2. Coordination r4 checked, proposed ESC-C001 r2 supersedes r1. Unchanged digest.

## Implementation assignment

ESC-P01-B1-AR2 passed D2 on the unchanged starting artifact. F1 and F2 resolved for design only. Coordination r5 activates ESC-C001 r2 for p02 onwards, no incoming notices. A owns the entire p01 batch and technical evidence. Implementation and focused checks underway, review and acceptance outstanding. Session-only Playwright headless shell 1193 verified at PLAYWRIGHT_BROWSERS_PATH=/tmp/openbot-esc.ZHksuZgJ/verified-browser.

## ESC-P01-B1 technical implementation checkpoint

Coordination r5 checked. ESC-C001/r2 is active for the downstream phases. No incoming
notices. AR2 passed D2 before implementation. This working change has not entered batch
review or been accepted.

The init migration and the company adapter now share the three kinds, fixed source/lifecycle
identity, reserved slug, local root operators, stand-in maps and source-serialized quota
admission. Operator membership projects structural owner level separately from effective
content clearance. The content fence applies to writes from both a logged-in user and
an internal producer. Existing authenticated owner, management, workflow, room, participant
and reader paths consume the gated facts. Production switchers, usage, deployment inventory
and cross-company notification lookup exclude sandbox companies. Interactive scoped company,
HTTP and MCP layouts render a banner. The reviewer write distinguishes a stand-in from
an opted-out person and does not enqueue a delivery for a stand-in.

Retained preliminary evidence on PostgreSQL 18.7 (session fixture `open_bots_test`, port 56834):

- `SQLX_OFFLINE=false cargo sqlx migrate run` applied the current init schema after a
  session-local database recreation. See `logs/p01-migration-verified.txt` for the run
  preceding the latest reviewer-guard delta.
- `psql "$DATABASE_URL" -X -v ON_ERROR_STOP=1 -f <phase-docs>/logs/p01-db-functional-smoke.sql`
  completed the rollback-only assertion block. It proves raw database invariants exercised
  there. It does not substitute for the Rust use case, handler, reviewer or quota tests.
  See `logs/p01-db-functional-smoke-retry.txt`. Earlier smoke runs exposed TTL parsing,
  historical principal ownership, and a production attribution trigger, which were corrected.
- `npm run check:css`, `scripts/transport-boundary-check.sh`,
  `python3 scripts/integration-boundary.py`, and `python3 scripts/check-integration-docs.py`
  passed. See `logs/p01-css-check.txt` and `logs/p01-boundaries.txt`.
- Pre-change `SQLX_OFFLINE=true cargo test --locked --offline --lib -- --list` was stopped
  after 11 minutes without an inventory. It was still compiling the crate using full debug
  info. No tests were removed or moved. See `logs/baseline-lib-list-build.txt`.
- The current sandbox discovery first compiles the library test runner with
  `CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=1` under the repository network guard.
  No focused Rust test pass is recorded yet. Prior compile diagnostics are retained in
  `logs/p01-initial-offline-check.txt`, `logs/p01-offline-check.txt`, and
  `logs/p01-check-and-compile.txt`. When each then-current error was fixed, the next compile
  used the corrected source. The preflight verified PostgreSQL through the network guard.
  Docker is missing locally, and a session-owned Playwright browser is available for later
  required browser checks. See `logs/baseline-environment.txt` and the session resource notes.

The new Rust cases cover all five p01 sources and add real handler catalog/banner and
decision park coverage. The p02 decision submission must still prove two-actor attribution
through its control operation. The p03 setup copy must calculate and preserve ceiling and
stand-in provenance. p04 owns explicit teardown, live renewal and promotion mapping.

The latest schema, including the stand-in-only sandbox reviewer guard, migrated cleanly
after recreation. The rollback-only SQL probe passed with actual reference rows on both
foreign tenant edges and with valid local controls. See `logs/p01-latest-migration.txt`
and `logs/p01-db-functional-smoke-final.txt`. Formatting and whitespace checks passed in
`logs/p01-format-and-diff.txt`. The two run-count browser protocol cases passed using
`CHROME_PATH` set to the installed system Chrome. See `logs/p01-run-count-browser.txt`.
Trail rebuilt the ignored source graph, including all six new Rust source files.

### Current consumer audit

- The init schema retains canonical structural membership facts and makes
  `membership_of` the authorized projection. `sandbox_operator_allowed` shares
  production source role, level, readiness and expiry with explicit operator entry.
  Company and administration persistence call entry for a direct target. The room
  pause/claim, provisioning result, participant, workflow access and viewer readers
  follow current membership. Structural owner and lifecycle writers retain their
  separate database witness.
- `sandbox_companies` records creating, ready and deleting rows. The transaction in
  company/sandbox.rs takes the account and source locks, checks the per-kind count,
  takes one deployment quota lock and creates the company, lifecycle and root.
  Attribution triggers and ordinary company, usage and operator reports apply
  production selection. The two-count protocol remains pending the competing Rust
  claimants, so the SQL smoke supplies neither race outcome.
- The stand-in identity map retains its source UUID and adds the no-notice reviewer
  disposition. Department role resolution and reviewer authoring recognize the
  mapped stand-in. The decision park path has a Rust fixture for an actual reviewer
  snapshot. The application-mediated dual-identity decision remains a p02 criterion.
- The content fence applies at the database writer and the authenticated skill,
  knowledge, participant and workflow readers use effective content clearance.
  The pure SQL proof directly exercises knowledge insertion and the immutable
  published ceiling. It does not prove Blueprint application behavior.
- Root bootstrap intentionally omits an operator's ordinary address or external
  memory namespace. Company scope UI reads mark interactive sandboxes in their
  shared shell, including the HTTP and MCP connection catalogs. Workspace,
  promotion and richer banner navigation follow group 04.

The retained `source_modules` test executable ran all eight module-wiring assertions
against the live worktree, including the new files, with no failures. The harness source
is unchanged from the base. This exercised the module gate while Cargo held the target
lock. See `logs/p01-source-modules-retained-runner.txt`. A final Cargo invocation remains
part of the required focused checks.

### Focused database results on current source

The session-owned PostgreSQL 18.7 fixture exercised all ten new tests using the repository
network guard and the locked test runner. The reduced-debug profile avoided the full
debug baseline's resource load. The macOS linker emitted a compact-unwind capacity
warning. Test discovery and execution completed despite that warning.

| Contract | Executed cases | Result |
| --- | --- | --- |
| Company schema, lifecycle and raw content boundary | `sandbox_model_enforces_kind_provenance_slug_and_root`, `sandbox_model_content_fence_bounds_internal_knowledge_and_messages` | 2 passed |
| Production selection, current interactive access and actual HTML | `sandbox_visibility_keeps_company_lists_and_attribution_production_only`, `sandbox_visibility_direct_ui_marks_only_an_operator_interactive_sandbox` | 2 passed |
| Current source gates and effective owner clearance | `sandbox_auth_entry_revocation_and_ceiling_share_one_gate`, `sandbox_auth_creator_cannot_write_a_skill_above_the_ceiling` | 2 passed |
| Source and sandbox FK scope, simulated roles, and actual decision park | `sandbox_identity_maps_only_local_standins_and_source_people`, `sandbox_identity_park_records_standin_review_without_email_or_opt_out` | 2 passed |
| Source and deployment quota arbitration | `sandbox_quota_same_source_competing_creators_leave_one_winner`, `sandbox_quota_competing_sources_share_the_deployment_limit` | 2 passed |

Discovery was `scripts/test-network-isolation.sh cargo test --locked --offline --lib sandbox_ -- --list`.
Two matching tests per p01 family are in `logs/p01-discovered-counts.txt`.
Execution was `scripts/test-network-isolation.sh cargo test --locked --offline --lib -- sandbox_model_ sandbox_visibility_ sandbox_auth_ sandbox_identity_ sandbox_quota_`.
Exactly ten ran and passed in 11.33 seconds. See `logs/p01-focused-tests.txt`.
Both commands used `CARGO_BUILD_JOBS=1 CARGO_PROFILE_TEST_DEBUG=0` and the session database.

Production regression discovery and execution used the same guarded Cargo/libtest runner
with filters `company_access_ company_invite_ root_role_consumer_ workflow_reviewer_principal_
blueprint_export_authorization_ knowledge_run_level_ company_load_ room_turns_ workflow_direct_
dashboard_`. The runner discovered and executed 98 tests and all passed in 119.75 seconds.
See `logs/p01-existing-regression-list.txt` and `logs/p01-existing-regressions.txt`.

The ordinary Blueprint skill operation has no access-level input. Blueprints create a public
skill through `create_company_skill_on` and preserve the current level through
`update_company_skill_on`. Both go through the shared skill writer. The above-ceiling case
therefore uses the real skill application path and a direct internal writer, where a higher
level is expressible. The Blueprint authority/export regression is exercised separately.

### Final surface correction and Cargo checks

The direct production onboarding pages use a production-owner resolver, and the same
classification is enforced at the onboarding transaction entry. The standalone Local
Agents page uses the shared sandbox banner with its already-authorized company context.
The onboarding regression starts from a ready interactive sandbox whose caller is
proved to own it and checks the production onboarding route still returns not found.
This is a D1 visibility correction. Local-machine runtime and credentials are owned by p02.

Against the fresh session fixture, `SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets`
and `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` passed. The tracked
query cache is unchanged. The final source, including the onboarding and Local Agents
corrections, passed `SQLX_OFFLINE=true cargo check --locked --offline --all-targets`.
Logs are `logs/p01-sqlx-prepare.txt`, `logs/p01-sqlx-prepare-check.txt` and
`logs/p01-final-offline-check.txt`. These used `CARGO_BUILD_JOBS=1 CARGO_PROFILE_DEV_DEBUG=0`.
The direct Cargo source-module gate and targeted rerun were still pending at this checkpoint.

## ESC-P01-B1-R1 author evidence

The final guarded Rust run discovered and passed all 40 selected cases in 33.27 seconds.
It includes 11 new sandbox tests, with counts 2 model, 3 visibility, 2 auth, 2 identity,
and 2 quota. The onboarding test exercises the real GET handler with a proven sandbox
owner. The ordinary Blueprint creation and apply authorization cases exercised the
shared writer, and restricted skill export stayed refused. Remaining selected cases
cover onboarding, company CRUD, and ownership. Full names, command filters, counts and
execution are retained in `logs/p01-final-discovery.txt`, `logs/p01-final-counts.txt`,
`logs/p01-final-focused-tests.txt`, and the evidence manifest. The earlier supporting
production regression set passed all 98 cases. It predates the onboarding and Local Agents
surface correction, whose final Rust compilation and affected tests completed separately.

`SQLX_OFFLINE=true scripts/test-network-isolation.sh cargo test --locked --offline --test source_modules`
passed all eight cases in 11.93 seconds under the reduced-debug profile. Fresh migration,
SQLx preparation and cache check, locked offline all-target compilation, formatting,
whitespace, final CSS and final path boundaries passed. The rollback-only database smoke
exercised both TTL maxima and both cross-tenant stand-in edges. The run-count browser
protocol passed two cases. The native test link emitted the macOS compact-unwind capacity
warning and completed. The pre-change full inventory remains unavailable because its
resource-constrained build was stopped. No existing test was removed or moved.

Reviewed decision D2 and active notice ESC-C001/r2 remain the implementation contracts.
The dual-identity control submission, clone content selection, and teardown/renewal are
explicit downstream verifications. Full repository verification is reserved for the p03
stopping point.

Frozen review base and HEAD `e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418`.
Digest `9332d5932cc179f6ced3b6a168e1596f9825a607df2671abb950eb55817cc3b5`.
Exact exclusions `plan/01-eval-sandbox-companies/phases/p01/docs` and
`plan/01-eval-sandbox-companies/COORDINATION.md`. Coordination r5 rechecked before
freeze. The source inventory for review is `logs/ESC-P01-B1-R1.snapshot.txt`.
`logs/ESC-P01-B1-R1.evidence.json` passed the retained-evidence validator with
11 PASS entries. This establishes retained evidence identity. Independent review
and phase acceptance remain pending.

## Root R1 assignment

Root reproduced the R1 digest and validated all 11 manifest entries. B is assigned the frozen implementation against the original criteria. Coordination r5 active outbound ESC-C001 r2. No incoming changes. Awaiting verdict.

## 2026-12-26 pause at independent review

The host refused B's R1 response and a same-handle retry because the current session needs authentication with an authorized hardware key. No implementation verdict, notes or findings were received. AR2 passed only D2. Preserve the frozen implementation. Do not start p02 or p03 until the preceding phase passes. The user requested an end point after p03 and a handoff, which remains outstanding.

Root rechecked the R1 source snapshot, coordination r5, evidence manifest and diff formatting. The 11 manifest entries validated. The separate trail check returned 1 with eight candidate conflicts. See logs/R1-trail-check.txt for the exact lines. Review them as part of R1, recording whether the migration triggers, stand-in identity boundaries and company authority changes conflict with the cited decisions. This is open. No user authorization for commit, PR, deployment, or a substitute review. The evidence manifest predates that check.

Resume with [HANDOFF](HANDOFF.md) and run the verified command in logs/R1-resume-checks.txt. The credential-free script includes a macOS fallback for the snapshot tool's GNU realpath flags. If any identity has changed, reconcile the source and retained checks before further review. No full repository verification yet. Run the required full gate at the requested p03 stop.

## R1 retry requested

The user requested a retry on the same thread. Root reproduced the frozen R1 digest, retained hashes, coordination r5 with active outbound ESC-C001 r2 and all 11 manifest entries. Same B assignment and scope. No changes to the implementation.

## ESC-P01-B1-R1 resumed · 2026-12-26

The implement-astra-reviewed-2-3 successor /root 01a2b250-eb16-7280-921a-ab9585b3f4ce (turn_context gpt-6.3-astra/high) verified predecessor task_complete and adopted coordination r6 per handoff. No new obligations. ESC-C001 r2 active outbound. Host compaction threshold unknown. Fresh independent /root/reviewer requested gpt-6.3-astra/high. Separate /root/author gpt-6.2-sol/xhigh required for corrections and subsequent phases. No worker reuse from prior session. Original scope, resources, preserved work, exclusions and e1c8c8e review base/HEAD remain as recorded. Before writer transfer, bash logs/R1-resume-checks.txt from the repo root via its phase path passed hashes, exact snapshot, coordination r5 and 11 evidence entries. Compare current authority against logs/coordination-r6.txt henceforth. Reassess all eight Trail candidates in review. Frozen pending R1 verdict. Sequential scope ends with p03 handoff and repository full gate.

Reviewer /root/reviewer 01a2b252-5bc6-7563-8dbb-efd4ceb17293 verified gpt-6.3-astra/high by turn_context, separate context. Root provisioned session-only PostgreSQL 18.7 (loopback 50243, open_bots_test, pg_stat_statements top, utility off, both parameter log limits zero) in /tmp/esc-01a2b250.JplGoXdQ. Exclusive B use during R1. Guarded psql probe and SQLX_OFFLINE=false cargo sqlx migrate run passed, followed by exact R1 snapshot match. Use the existing target cache serially. No shared reset, commit, deployment, external messages or scope beyond p03 authorized.

## ESC-P01-B1-R2 correction assignment

R1 returned changes required. All [F3 through F11](agent-review-findings.md#esc-p01-b1-f3) actionable. Root independently matched R1 snapshot and coordination r6, ESC-C001 r2 outbound. Reuse D2 unless an invariant needs to change. /root/author is assigned correction of all nine findings and the corresponding production-path tests in one round. The author owns appended technical TASK sections through R2 freeze, including updated verification mapping and evidence. Root owns status and HANDOFF. Reuse original exact snapshot exclusions and review base. B released the isolated fixture to A. Use only this disposable cluster. No parallel writer. Preserve R1 evidence. Full verification remains due at the end of authorized p03 scope.

### R2 implementation checkpoint

Author /root/author 01a2b25a-89af-7063-9df7-8c7878ad1934 verified gpt-6.2-sol/xhigh. Coordination r6 matched the pinned copy at entry and before work on the shared SQL authority and reviewer contracts. ESC-C001 r2 outgoing, no incoming notices. D2 applies unchanged. No later phase work.

The direct audience checks now require current person membership for an operator, including the public-agent branch. The lifecycle removal fence permits company teardown and rejects standalone deletion. The deferred stand-in removal fence permits principal teardown and rejects replacing its mapping while the principal remains. Account deletion checks retained creator and source children under the existing account and company locks before deleting any company data. Authenticated company access carries banner facts. Model and MCP credential writes require a production tenant after acquiring their existing locks. Reviewer resolution selects simulated holders in sandbox runs. Followed stand-ins store an immutable reviewer seat with no notice proof, and learning evidence reads use effective content clearance.

The first guarded fresh init migration on PostgreSQL 18.7 (loopback 50243/open_bots_test) passed. The first offline compile reported a Blueprint principal decode error conversion, now corrected. See logs/p01-r2-migration-attempt.txt and logs/p01-r2-compile-attempt.txt. Regression tests and final gates are in progress.

| Finding | Production or schema path | Discriminating assertion |
| --- | --- | --- |
| F3 | Direct inbox/target/participation and management readers against retained owner rows | Current sandbox and production owners pass. Demoted/expired/attempt owners do not disclose or reach the target, including an open agent. |
| F4 and F5 | Database replacement transactions, source retirement and actual owner deletion cascade | Ready lifecycle, live labeled content and stable original provenance survive a refused replacement. Source witness may disappear and company teardown remains allowed. |
| F6 | HostAccountDeletion | Demoted creator with retained sandbox receives conflict and account, production ownership, lock and sandbox rows remain. An ordinary account deletes. |
| F7 | Admission, park and current/retained reviewer assignment, learning manager selection and Blueprint preview | Mapped role holders occupy review seats and load correctly. Real operators and notices are absent. Production role-follow coverage passes. |
| F8 | Learning evidence and review projections with two level-3 operators | Creator and second operator receive the same visible evidence, signal IDs and run projection. |
| F9 | Company selection, invitations, scoped and global user surfaces, edit and reviewer paths, ceiling/expiry/quota checks | Identifiable positive controls distinguish filtering, live authority and bounded writes from empty fixtures or generic errors. |
| F10 | Shared layout and MCP/HTTP standalone layout | Current sandbox renders retained UTC expiry, source link and optional base digest. Production and refused access use their regular paths. |
| F11 | Authenticated key replacement and token replacement | Managed sandbox connection refuses change and its revision or key storage stays unchanged. Production controls persist changes. |

Discover each selected test before execution with the guarded libtest runner. Re-run the isolated init, SQLx cache, locked offline compile, formatting, modules, affected boundaries and UI checks after changes, then refresh/check Trail and freeze R2. Full suite remains scheduled for p03.

### R2 regression fixture and intermediate checks

The updated source migrated successfully from an empty isolated database. The retained B direct SQL showed no membership, direct view, inbox, participation or notification visibility for the deleting interactive and attempt owners. Adapted rollback-only replays of the B lifecycle and retarget scenarios hit the named removal constraints with deferred checks forced. Level-3 content and the original source identity survived. Explicit company deletion cascaded through both kinds of child. Logs p01-r2-sql-smoke.txt, p01-r2-scope-replay.txt and p01-r2-standin-replay.txt. SQL function smoke also found no managers/role for absent rows and refused an item above the effective clearance in p01-r2-sql-signatures.txt. The Trail note l-0caf0758 records the replacement and cascade behavior and names only its schema and tests.

The second compile attempt reported a test-only private ChannelWrite import and the existing MCP HTML test's old signature while source edits were ongoing. Both causes were corrected and the stale attempt stopped after diagnostics. Guarded test discovery is compiling from the updated source. All previously selected tests remain present. The credential sweep also found ordinary Vault attachment through host consent. Its destination fence checks production, with a proposal case for a current operator and the production control. The raw HTTP secret persistence trait had no live caller in the exhaustive caller/string search. Deployment runtime credential resolution and the blanket storage wall belong to p02.

The focused transport fixture and boundary, integration boundary and integration documentation checks passed. The browser run-count protocol passed both existing real-browser cases. A separate DB test seeds real admissions in production and an interactive sandbox. That test exercises the server-side source of the counters, dashboard, usage, work and notification filtering. The browser fixture checks the rendering protocol independently of tenant selection. Generated CSS is current. The p01-r2-*.txt logs retain each check.

Trail build refreshed the graph. The preliminary Trail heuristic report retains seven candidates from R1. The root membership edit derives current roles before checking admission, and does not change teardown ordering or treat real admins as simulated reviewers. The sandbox schema declaration does not change the direct-run constraint or the retirement lock order. Its lifecycle trigger is separate from the rerun and wakeup FK guards, and the synthetic address stays in the internal mapping. The member authority query does not move the production invitation fence. The prior candidate about missed content consumers prompted the effective-level and escalation checks in this round. See logs/p01-r2-trail-check-initial.txt.

The retained R1 runner passed two production followed-review regressions and company CRUD during the native build wait. Its per-test database helper embeds the R1 migration, so this is a baseline control only. See logs/p01-r2-r1runner-baseline.txt. The R2 discovery and affected regressions still require the new runner.

The host reported a hardware-key authentication error on the coordinator while the author remained able to work. Author verification continues on the isolated fixture. Independent recheck and acceptance require the coordinator session to resume. No dependent phase is authorized from the pending R2 checkpoint.

The stand-in insert guard shares the source principal fence against retirement. The private-database race observed the mapping transaction blocked on the retiring principal. On retirement commit the mapping failed at sandbox_standins_kind and left no map. Run the retained standalone probe with scripts/test-network-isolation.sh python3 and logs/p01-r2-standin-race-smoke.py from the repo root with the isolated environment loaded. The first fixture used a person without a root witness and was refused on setup. The corrected probe supplied the witness, as does the durable competing-transaction test.

### R2 first linked regression run

The first R2 runner discovered 21 sandbox cases. The guarded trial ran all 21 and two production followed-review controls. It passed 19 cases, including direct authority and management, both replacement fences, real account deletion, login/invitation refusal, quotas, sandbox notices and both role-based reviewer modes, and direct UI and credential controls. Four cases exposed fixture assumptions. The ordinary Blueprint reader rejects all restricted skill revisions, so the final case expects exact refusals from both preview and apply, checks the restricted revision and count, and applies a public skill in a separate sandbox with a stand-in role holder. The lifecycle test now expects the precise deletion constraint. The activity test now seeds a valid agent-backed usage call. The learning test raises the source run's level through its runtime helper before terminal state, then verifies refusal above the ceiling. `logs/p01-r2-first-sandbox-run.txt` retains the trial. A new guarded discovery build covers those changes, the Vault proposal control, and the concurrent stand-in/source-retirement regression.

While the corrected binary rebuilt, the first R2 runner passed 37 additional production regressions against the final migration, including ordinary agent/person escalation and notice selection, concurrent account versus company deletion, model usage provenance, and the production learning-worker review. The logs are p01-r2-first-production-discovery.txt and p01-r2-first-production-tests.txt. The corrected sandbox tests still depend on the new binary. The refreshed Trail graph has 49,857 nodes, and the current check still returns 1 for the same seven heuristic matches discussed above.

The retained `source_modules` runner discovered eight cases and passed all eight while reading the current checkout. The normal Cargo target command remains in the final gate. The updated source candidate is `235fc1c66b582a98117c3df2811dbca1321a76b9e2677da66f33574056dfa889` at the recorded HEAD and exact exclusions, with coordination r6 byte-matched. This is a working checkpoint. Corrected Rust discovery and execution, SQLx cache verification, offline compilation and the normal source module test are still pending.

The second R2 runner discovered 22 sandbox tests and passed 258 of 259 selected tests. The skill Blueprint preview and apply, lifecycle delete, scoped activity, Vault control, and competing mapping cases all passed. The learning reviewer parked with the stand-in and no notice, and both operators had visible department source evidence. The second operator lacked view access to the private pass desk for the ordinary decision reader. The final fixture checks that refusal, verifies that test account, and adds only a direct view grant on the pass desk before checking both readers' projected source IDs and run link. It leaves the operator's root-only membership and simulated reviewer assignment as designed. Source implementation and migration stayed at the second runner's versions. Logs p01-r2-second-trial-discovery.txt and p01-r2-second-trial-tests.txt retain the actual run.

### R2 production-path verification map

The final guarded discovery log lists 269 cases, including 22 sandbox cases across `sandbox_model_` (4), `sandbox_visibility_` (4), `sandbox_auth_` (5), `sandbox_identity_` (6), and `sandbox_quota_` (3). The individual F8 replay is already green. The aggregate execution and Cargo gates are completing.

| Finding | Discovered test or gate | Distinguishing assertion |
| --- | --- | --- |
| F3 | `sandbox_auth_direct_resolvers_deny_retained_demoted_expired_and_attempt_owners`, `sandbox_auth_entry_revocation_and_ceiling_share_one_gate` | The direct inbox list and open adapter, view/participation/notification SQL and public-agent recipient all separate current owners from retained demoted, expired, deleting and attempt owners. The management adapter checks root, unit, agent, definition creation and definition management, plus named/default choices. Production and current interactive controls pass. |
| F4 | `sandbox_model_ready_lifecycle_cannot_be_replaced_over_retained_content`, `sandbox_model_enforces_kind_provenance_slug_and_root`, and the B scope replay | A ready level-3 lifecycle and document survive the refused replacement, either ceiling edit and attempted state regression. The B standalone replay also verifies company teardown cascades. |
| F5 | `sandbox_identity_maps_only_local_standins_and_source_people`, `sandbox_identity_original_witness_survives_replacement_retirement_and_source_principal_deletion`, `sandbox_identity_concurrent_retirement_fences_a_new_standin_mapping` | The surviving mapping round-trips both tenant edges and its original person across forbidden retargeting and source retirement. Physical deletion removes only the live witness. A competing insert waits for source retirement and then refuses without leaving a map. |
| F6 | `sandbox_model_host_account_deletion_keeps_demoted_creators_retained_tenant`, `memory_scope_competing_account_deletion_and_company_delete_never_deadlock` | Actual account deletion refuses with a retained sandbox and run lock after demotion, preserving the account, production ownership, sandbox and lock. The ordinary deletion control succeeds and competing ordinary account/company deletion terminates. |
| F7 | `sandbox_identity_role_admission_parks_only_the_mapped_holder_in_both_review_modes`, `sandbox_identity_park_records_standin_review_without_email_or_opt_out`, `sandbox_auth_creator_cannot_write_a_skill_above_the_ceiling`, the learning regression, and `workflow_reviewer_follow_` | Explicit, frozen-role and followed-role park paths record stand-ins. Followed assignment serialization and ordinary production notice behavior have coverage. Learning-manager selection records the simulated seat. Public Blueprint preview/apply loads a stand-in role holder. An ordinary real account fails submission and sandbox reviewer notice counts stay zero. |
| F8 | `sandbox_auth_learning_review_uses_simulated_managers_and_effective_operator_clearance`, `learning_fold_effectiveness_counts_idle_and_review_view` | The source run raises to level 3 through runtime persistence before completing, and refuses level 4. Both level-3 operators see the same visible department evidence, source IDs in the decision, and source run link. The second account demonstrates that ordinary pass-desk access is required. Its test fixture adds a verified view grant only, with the simulated seat still assigned to the stand-in. The scripted local model connection is fixture-only. |
| F9 | `sandbox_visibility_keeps_company_lists_and_attribution_production_only`, `sandbox_visibility_activity_uses_current_scope_and_production_rollups`, `sandbox_visibility_direct_ui_marks_only_an_operator_interactive_sandbox`, `sandbox_identity_standin_cannot_authenticate_or_be_invited_as_a_real_member`, `sandbox_auth_creator_cannot_write_a_skill_above_the_ceiling`, `sandbox_quota_` and F3–F8 above | Identifiable admitted runs, tasks, usage and notices prove global production rollups and direct company scope. Work and run counts show each scoped waiting run, and the notification deep link resolves the production receipt only. User defaults, stand-in login and invitation refusal, legal and illegal skill revisions, exact restricted Blueprint preview/apply refusals with a public apply control, demoted creator denial, and both kinds' limits/TTL are exercised. The browser cases drive the run-count protocol separately from the durable tenant/run fixture. |
| F10 | `sandbox_visibility_direct_ui_marks_only_an_operator_interactive_sandbox`, `sandbox_visibility_production_onboarding_refuses_a_current_sandbox_owner` | Actual HTTP shared and integration layouts display retained UTC expiry, source link and available base digest for the qualifying operator. Production selection and pages have normal rendering, and foreign and attempt direct access refuse. |
| F11 | `sandbox_auth_operator_cannot_replace_model_or_mcp_credentials`, `vault_binding_same_private_account_has_separate_http_and_mcp_grants`, `vault_binding_missing_consent_destination_and_shape_denials_are_non_mutating` | A current sandbox operator cannot replace model keys or MCP tokens or propose normal Vault attachment. The tests verify retained revision/storage and production controls. The runtime resolver and database-wide credential fence remain tracked under p02. |

The p02 dual-identity control, p03 clone selection and final repository suite, and p04 renewal/explicit teardown remain downstream. The related production scope uses guarded reviewer and escalation, workflow direct and access-level, company/root and invitation, dashboard/model usage, Blueprint, skill, notification, run-count and Vault targets. Discovery and execution logs identify each actual selection.

The final aggregate run discovered and passed all 269 selected cases, including all 22 sandbox cases. No cases failed or were ignored. It took 271.92 seconds on the isolated PostgreSQL fixture under the network guard. The separate F8 replay passed in 6.31 seconds. The production library and the normal source-module target verify separately through the final Cargo gate. Final formatting and whitespace checks passed. Trail rebuilt 49,858 nodes and still produced the seven documented heuristic matches, with exit 1 retained.

The production-path test results and final learning fixture identify source candidate `0506cc9fef1a646cb377bb5405ed9758f5455baa7813410f1e71eb1b85534f82` at the recorded HEAD and exact exclusions. Coordination r6 byte-matched again after guarded SQLx preparation. The checked-in `.sqlx` files matched the regenerated cache. The cache check, locked offline check and standard Cargo module test still run before freeze.

### Frozen author artifact ESC-P01-B1-R2

Guarded SQLx preparation completed in 8m 34s and reproduced the checked-in query metadata byte for byte. The `--check` run passed in 52.74s. Locked offline `cargo check --all-targets` passed. The normal Cargo `source_modules` target discovered eight and passed all eight in 9.90s after its native build. The native linker emitted the macOS compact-unwind size warning. The migration and B SQL replays, 269 focused Rust cases, two browser cases, formatting, CSS, transport and integration gates all passed. `trail check` returned 1 for the seven matches with the dispositions in the R2 intermediate notes. The retained manifest identifies that checker outcome as `FAIL` and records the p02/p03 checks as `NOT EXERCISED`.

Coordination r6 byte-matched before freeze, with ESC-C001 r2 outgoing, no incoming notices, and D2 unchanged. Review base and HEAD are `e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418`. The skill snapshot excludes only `plan/01-eval-sandbox-companies/phases/p01/docs` and `plan/01-eval-sandbox-companies/COORDINATION.md`. The frozen digest is `0506cc9fef1a646cb377bb5405ed9758f5455baa7813410f1e71eb1b85534f82` in [the R2 snapshot](logs/ESC-P01-B1-R2.snapshot.txt). The [R2 evidence manifest](logs/ESC-P01-B1-R2.evidence.json) passed `check-evidence.py --expect-artifact` with 13 PASS, 1 FAIL (Trail heuristic), and 2 NOT EXERCISED entries. Output is in [the evidence validation log](logs/p01-r2-verify-evidence.txt).

A was `/root/author` `01a2b25a-89af-7063-9df7-8c7878ad1934`, verified `gpt-6.2-sol/xhigh`. The retained Trail context counters show at least an estimated 1.28 million tokens saved. The author releases the frozen source and the isolated fixture for independent recheck. Phase acceptance, the findings record and the handoff status remain with B and the coordinator.

## R2 independent recheck

Root resumed after the user requested continuation. Recomputed 0506cc9fef1a646cb377bb5405ed9758f5455baa7813410f1e71eb1b85534f82 and matched the full R2 snapshot, coordination r6 and retained manifest (13 PASS, Trail FAIL, 2 downstream NOT EXERCISED). Whitespace check passed. Assignment to existing B for F3–F11 and changed paths, including the seven Trail candidates. The worktree remains frozen. B alone has the disposable fixture until verdict.

## Accepted in phase · ESC-P01-B1-R2

Root verified the review verdict, notes and every F3–F11 disposition, matched the full snapshot again and ran check-evidence.py --expect-artifact after B released the fixture. The review base and HEAD remain e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418. Accepted 0506cc9fef1a646cb377bb5405ed9758f5455baa7813410f1e71eb1b85534f82 in phase under D2 and coordination r6 with active outbound ESC-C001 r2. Exclusions remain this phase's workflow docs and plan COORDINATION.md only. Reused the final R2 manifest as acceptance evidence, SHA256 031215ba98185c7d72c6906e76d50d655e7375d2600ad2cce9b204168bbc69d6. Trail exited 1. Root accepts the seven dispositions in [B's notes](agent-review-notes.md#esc-p01-b1-r2) because the warnings do not describe the implemented authorities, witnesses or lock order. No check was disabled. The two unexercised downstream obligations transfer to p02 and p03. No claim of integrated acceptance or full-suite verification. P02 now receives the same worktree and private fixture serially.
