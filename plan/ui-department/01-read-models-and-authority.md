# Batch 1 — Read models, metrics, and authority

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Depends on: the department, workflow-run, attention and unit-budget implementations on main
(`a1cdb2d5`), including Plans 04 (root unit), 06 (delegated administration) and 07 (unit
resources and spend caps) as `docs/departments.md` describes them.

## 1. Establish a single authorized read path

Add a focused department-workspace application module alongside
`src/application/use_cases/department.rs`. It coordinates existing department, channel-reader,
workflow, and attention ports. HTTP handlers parse input and render results; they do not query SQL
or decide authorization. Keep the read DTOs in the application layer, not in HTML renderers.

Resolve company access first (`readable_company`), then three sets once per request, each from
its existing owner:

- **Visible departments**: `DepartmentUseCases::visible_departments` — every department for the
  owner and root admins; otherwise those the reader belongs to or holds a role in, plus every one
  they manage. Every company member belongs to the root, so the root is always visible.
- **Managed departments**: `DepartmentUseCases::managed_units` (owner, root admin, or `lead` of the
  department or an ancestor; agents manage nothing).
- **Inspectable desks**: the reader's readable desks (`readable_channels`) whose department is
  managed. This is the batch form of `WorkflowOperation::Inspect` for a desk association
  (`authorization.rs`: desk view access **and** `ManagementTarget::Unit(desk.department_id)`), so
  every count is of work the reader could already open one run at a time. A test proves the set
  equals per-desk `authorize(Inspect)` over a fixture with mixed grants.

Validate a selected department against both the company and the visible set, including fragment,
refresh, detail-tab, member, and desk requests. An unknown, foreign, or invisible department is
not found; an infrastructure error is an error, not an empty department.

Capability predicates for settings links (`manages`, `manages_placement`, `assigns_roles`,
`manages_members`) currently sit in `pages/company_departments.rs`. Move them into the application
layer as one `DepartmentCapabilities` value computed from the managed set and membership, and make
both the existing Departments tab and this workspace use it. Every write still checks its own
target; these only decide which links appear.

| Reader | Structure and membership | Operational data | Configuration links |
| --- | --- | --- | --- |
| Owner / root admin | All departments | Inspectable desks (all they can view) | Per the Administration table; company settings for the owner |
| Root lead | All departments (manages all) | Inspectable desks | Per the Administration table; not company administration |
| Lead of a child department | Visible set: own departments, managed subtree | Inspectable desks in the managed subtree; an ancestor-lead without a desk's view grant does not see that desk's work | Per the Administration table, e.g. members and desks of the departments they manage, roles and names of their children |
| Plain member | Departments they belong to or hold a role in | None: restricted state linking to My work, no team totals | None |
| Outsider / cross-company identifier | No disclosure | No counts, labels, avatars, or links | Refuse (`404`) |

Readers without inspectable desks in a department get the restricted state in its operational
slots, not misleading zeroes. Keep available membership/charter details and only readable desk
links. Do not call a manager-only endpoint and catch its denial as a normal empty result.

A hidden ancestor does not become visible because a descendant is visible (a member of a
grandchild need not see its parent). Render such a department below the root in a separate group
marked “Parent unavailable”, with no parent connector; never leak the ancestor's name,
identifier, counts, or hidden child count. Do not expose inaccessible data in HTML/data attributes.

## 2. Define the data contract before rendering

Use typed request values for view, tab, sort, date window, department identity, and cursors. A
workspace projection contains:

- Company and visible department summaries: id, visible parent, name, description, icon, optional
  lead identity/avatar/kind, distinct people/agent membership counts, and permitted capabilities.
- Company-wide totals and directly owned department totals, supplied by one grouped read per
  metric source over the inspectable desks. There is no unassigned remainder: every desk has a
  department, and work not on a desk is outside these totals (labelled).
- Selected department: charter, lead, bounded member/desk previews, attention preview,
  work preview, metrics, and authorized links.
- Result metadata: fetched-at time, explicit empty/restricted/error states, page cursors, and
  truncation flags. Exact totals are separate from preview/page lengths.

Do not call `department_view` once for every card: it currently fetches a department's full
members/roles/desks. Extend the existing department port with a batch summary read and bounded
detail pages. Batch principal/avatar enrichment by unique principal ids.

## 3. Metric definitions

Department attribution follows the desk's current `department_id`, matching the run board's
department filter (`RunFilter.department`, `RunBoardScope.department`). Moving a desk changes
current attribution, including completed work; document that this is an operational view, not
historical accounting. Runs on an agent's direct address or associated with the company are on
no desk and in no department; agent membership never attributes them. Counts are direct
ownership only (user decision 2026-11-21); spend caps, which count a subtree, are shown separately
and labelled as such.

| Label | Exact meaning | Destination |
| --- | --- | --- |
| Running | Distinct top-level runs in `RunStateName::Running` | Department Work tab, Running filter |
| Waiting | Distinct top-level runs in `RunStateName::Waiting` | Department Work tab, Waiting filter |
| Need attention | Eligible TeamWork attention items, deduplicated by `(source_kind, source_id)`, narrowed to the inspectable desks exactly as main's one-department view narrows (`company_items = false`, `direct_items = false`) | Attention section/list with the same predicate |
| Done today | Top-level `Succeeded` runs whose `finished_at` is within today's UTC boundary up to the read's cutoff | Work tab, Succeeded + same time window |

The Today control has an explicit “Today (UTC)” label or accessible explanatory text. Also offer
Last 7 days and Last 30 days using rolling UTC windows. Change the fourth label to “Done in period”
for those windows. Only the completion metric follows this selector. Running/Waiting remain
current; attention retains its source-owned eligibility/retention policy. Do not silently use
`BoardWindow::Day`'s rolling 24 hours as calendar Today.

Attention is actionable **items**, not a lifecycle state. A waiting run can own a decision, and a
run can own several actionable items. A tooltip explains that these indicators overlap; never
sum the four values into a total-work number. Fetch attention counts from the same source
eligibility logic as the displayed list, not from `OperationalSummary` sums or a capped page.

Queued, Failed, and Cancelled remain explicit Work-tab filters. Show a small “N queued” link
beside the work preview if needed; do not quietly label queued runs Running or Waiting. Successful
runs remain immutable under the existing transition guard. A valid failed-run retry moves back
to its open state and contributes no successful completion.
Child runs remain available through their parent; do not double-count them in top-level metrics.

Company totals count each authorized source once; they are not sums of subtree rollups. Every
department node, the root included, shows direct ownership only; the root card counts the root's
own desks, while the summary strip counts the company. Because each counted item sits on one
inspectable desk, the summary equals the sum of the visible cards' direct counts; a test asserts
this. Directory search and pagination filter the directory, **not** the company summary. Label
that scope.

### Attention for managers (user decision 2026-11-21)

Main serves the TeamWork queue to company administrators only (`AttentionUseCases::list`). For
this workspace, a department manager also reads TeamWork items, but only for the inspectable
desks of departments they manage, with company-associated and direct-address items excluded.
Add this as a named application entry beside `list` (not by loosening `list`), reusing the same
`AttentionQuery` and SQL. Owners and admins keep their existing scope. Each item's destination is
still authorized by its own route; a link a manager's destination would refuse (for example the
run board's company-level views) is replaced by the item's next-action text with an explicit
unavailable destination. B1 proves which source destinations a non-root lead can open.

## 4. Persistence and query shape

- Extend `DepartmentPersistence` (or a focused workspace read port it owns) for batch structural
  summaries (lead, people/agent counts, desk counts) and paged members/desks.
- Run counts reuse `WorkflowReads::run_board_counts(company, scope, cutoff)`: top-level runs grouped
  by state and desk, open states always and finished states at or after `cutoff`. The application
  keeps only inspectable desks and maps desks to departments. Bounded run previews and the Work tab
  page extend the owning workflow read with a desk restriction applied in SQL.
- Extend `AttentionPersistence` with a count grouped by desk over the same source relation as
  `list_attention`.
- Share attention source selection/eligibility between count and list queries. Do not copy the
  large attention predicate into a new department SQL string. Include action reconciliations,
  eligible failures/refusals, decisions, and delivery problems exactly as the source queue does.
- Parameterize tenant, desk visibility, department, window, and cursors. Scope joins by company
  as well as id. Apply authorization before aggregate counts or LIMIT; filtering in the browser
  cannot protect hidden work.
- Header, cards, and inspector reuse the same returned aggregate rows during one render.
  Preview reads may change between database statements; keep totals independent of preview
  lengths and refresh current state rather than pretending this is a durable historical snapshot.
- Use `COUNT`/grouping queries, not loops over all runs, attention pages, or per-department
  requests. Establish query plans with realistic row counts. Add an index only if the relevant
  EXPLAIN evidence warrants it.
- Bound payloads: directory/member/desk/work/activity pages default to 50 with maximum 100;
  inspector previews show at most 3 attention, 3 runs, 5 members, and 5 desks. The map renders
  at most 100 department nodes per request, plus a bounded selected desk preview. Support
  subtree loading/cursors and explicit “More departments” / “View all desks” links.
  Company summary aggregates still cover the authorized company, not just the loaded nodes.
- Enforce search length (200 characters), known enums, page-size bounds, cursor shape, and
  the existing query timeout at the server boundary. Distinguish empty from truncated/error.

## 5. Department icon and principal avatar

Add a persisted `DepartmentIcon` enum with a small fixed set: Building (the root's at creation),
Team (default for every other new department), Chart, Headset, Coins, Gear. Map these to the
existing renderer's icon registry, adding missing native icon paths there. The application enum
contains stable choices, not SVG. Any department, the root included, may change its icon through
its edit form, which follows the name/charter rule of the Administration table.

Carry the icon through the domain entity, create/update DTOs, all department SELECT/INSERT/UPDATE
mappings, JSON endpoints, create/edit forms, fixtures, and all entry points that create departments.
Add an allowlist CHECK in `migrations/20260817000000_init_schema.sql`; reset disposable databases
when the changed initial schema requires it. No backfill or legacy decoder. Unknown persisted
values fail visibly; API writes reject unknown choices.

Enrich `DepartmentPrincipal` or the dedicated presentation DTO with `Option<AvatarUrl>`,
selected from existing people/agent avatar fields. Reuse `avatar_bubble`, validated avatar URLs,
the initials fallback, and Person/AI labels. Do not generate or ship the sample people portraits.
A missing or deleted lead is “No lead assigned”; an agent lead is not rendered as a person.

## Focused proof before batch 2

Add tests prefixed `department_workspace_` for new behavior, using existing fixtures:

- Icon create/update/read round trips, invalid values at API and database boundaries, all creation
  entry points, existing membership/lead invariants.
- Person/agent lead, missing avatar, no lead, lead also a member, lead not a member, and one
  principal belonging to multiple departments.
- Two tenants; owner, root admin, root lead, child lead, grandparent lead without a child desk's
  view grant, plain member; a private desk; invisible parent; agent direct-address and
  company-associated runs excluded; foreign department/run/desk ids; count and link
  non-disclosure; inspectable desks equal per-desk `authorize(Inspect)`.
- Manager attention: a child lead sees exactly their subtree's inspectable items; a plain member
  is refused the team entry; owner/admin unchanged; counts equal the listed items.
- Spend panel: managers see `unit_budget_states`; non-managers get no panel and no figures.
- All six run states; parent/child runs; multiple attention items on one run; identical titles
  with different identities; completed/retried runs; exact UTC midnight and window boundaries.
- A capped preview must not cap a total; summary equals the sum of visible cards; over-100-node
  map; paging without duplicate/omitted results for a stable dataset.

Commands (use a dedicated disposable database and a real TEST_DATABASE_URL; no skip override):

The `UI_DEPARTMENT_SCHEMA_DATABASE_URL` and `UI_DEPARTMENT_TEST_DATABASE_URL` names below are
task-scoped shell variables holding those disposable URLs, not new application configuration keys.

```sh
SQLX_OFFLINE=false DATABASE_URL="$UI_DEPARTMENT_SCHEMA_DATABASE_URL" cargo sqlx migrate run
SQLX_OFFLINE=false DATABASE_URL="$UI_DEPARTMENT_SCHEMA_DATABASE_URL" cargo sqlx prepare -- --all-targets
SQLX_OFFLINE=true cargo check --locked --offline --all-targets
SQLX_OFFLINE=true TEST_DATABASE_URL="$UI_DEPARTMENT_TEST_DATABASE_URL" cargo test --locked --offline --lib department_workspace_
SQLX_OFFLINE=true TEST_DATABASE_URL="$UI_DEPARTMENT_TEST_DATABASE_URL" cargo test --locked --offline --lib department_
```

Record command, result, database isolation, and query-plan evidence. A no-diff SQLx cache is not
proof that runtime SQL strings work; the database-backed tests are required.

