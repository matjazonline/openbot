# Department workspace: map, directory, and department detail

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

> **Re-baselined 2026-11-21 on main `a1cdb2d5` (decision UI-DEP-WS2-D1 revision 1).** These
> documents were first written against `2df562d6`, before Plans 04–07 reached main. They now follow
> main as [`docs/departments.md`](../../../docs/departments.md) describes it: the company is its root
> department, departments are administered by whoever *manages* them, and units own resources and
> spend caps. The user's product choices of 2026-11-21 (managers see their subtree's attention,
> spend on the detail page, direct-desk metrics, Plan08 integrated when it lands) are folded in.
> The visual references and outcome are unchanged.

The original requirements and visual references are retained below. Implementation status,
review, verification results, and any remaining gaps are recorded in
[the phase task record](phases/ws2/docs/TASK.md) and [handoff](phases/ws2/docs/HANDOFF.md).

## Outcome and visual references

Add a dedicated Departments workspace to the existing application shell. It has two switchable
organization views and a full department page. The three supplied light-theme images are the
visual acceptance references, copied here byte-for-byte so the plan is self-contained.

| Reference | Required screen | Main interaction |
| --- | --- | --- |
| [Image 1: map](mockups/map.png) | Hierarchical department cards, company summary strip, selected-department inspector | Select a department; open its detail or settings |
| [Image 2: directory](mockups/directory.png) | Searchable department table with the same inspector and summary | Search/sort departments without losing selection |
| [Image 3: detail](mockups/department-detail.png) | Department metrics, attention items, current work, members, and desks | Follow work, review an item, or manage the department |

![Map reference](mockups/map.png)

![Directory reference](mockups/directory.png)

![Department detail reference](mockups/department-detail.png)

Original files: `artifacts/department-ui-mockups/organization-v2/01-organization-map-v2.png`,
`02-department-directory-v2.png`, and `03-support-department-v2.png`.
Names, portraits, examples, and numbers in these images are illustrative. Production displays
stored company data and authorized reads; it must not hard-code Acme, Support, or sample totals.

## Delivery order

| Batch | Document | Deliverable |
| --- | --- | --- |
| 1 | [Read models, metrics, and authority](01-read-models-and-authority.md) | Bounded authorized projections; icon persistence; avatar enrichment |
| 2 | [Map and directory workspace](02-map-and-directory.md) | Navigation, shared summary/inspector, tree, directory, settings entry points |
| 3 | [Department detail and actions](03-department-detail.md) | All five detail tabs and working destinations/actions |
| 4 | [Integration and verification](04-integration-and-verification.md) | Browser proof, real database coverage, documentation, final full-suite gate |

Run focused checks at each batch. Run the complete implementation gate once after all batches,
then rerun affected checks after fixes. Do not mark any batch implemented based on these mockups.

## Decisions that apply to all three views

- Use the existing Rust/Axum + server-rendered HTML + htmx + daisyUI/Tailwind stack and
  `ui_shell`. Add `UiSection::Departments`; retain the existing shell's branding, company
  switcher, theme preference, mobile navigation, request errors, and busy feedback.
- The primary screenshot target is light mode. Use theme tokens so dark mode remains functional;
  this plan does not implement the separate Grok design exploration.
- Map and directory use the same application projection, department identity, icon, lead avatar,
  membership counts, metrics, and selected inspector. Neither view may invent its own totals.
- Company navigation scope, selected department, view, search, sort, and detail tab are URL state.
  Direct loads, refresh, and browser Back/Forward must reproduce them.
- The company node **is the root department**: it has a real id, charter, lead, members and desks,
  and is the only department without a parent. Every desk belongs to exactly one department.
- A department card/detail counts work on its **directly owned desks**, not its subtree. Each work
  item sits on one desk and so in one department, so the company summary — each item the reader may
  inspect, counted once — equals the sum of the cards the reader sees. Work not on a desk
  (company-associated runs, agents' direct addresses) belongs to no department and stays on the run
  board; the summary is labelled “Work on department desks”.
- Follow main's authority. A person **manages** a department as the company owner, a root admin,
  or the `lead` of it or an ancestor. Operational data (runs, attention, activity) covers the desks
  the reader could already inspect a run on: desks they can view **and** whose department they
  manage — the predicate behind `WorkflowOperation::Inspect`. Managers therefore see their managed
  subtree, narrowed by desk grants; plain members see structure only and are pointed to My work.
  Team attention, company administration on main, is extended to managers for exactly those desks
  (user decision 2026-11-21). Settings links follow the Administration table of
  `docs/departments.md`; this UI adds no write path.
- Human and agent leads both work. Reuse validated stored avatars and the shared initials
  fallback. A lead need not be a member; do not count it twice or add it to membership implicitly.
- Store a small validated department icon choice (the root is created with the building icon).
  Do not infer identity from English names or permit arbitrary SVG/HTML uploads. Settings menus
  reuse existing management use cases.
- The detail page shows a department's spend against its daily/monthly caps to its managers,
  read-only and labelled as counted over the subtree, from the existing `unit_budget_states` read;
  caps are still edited on the existing department settings card.
- “Running,” “Waiting,” and “Done” describe top-level workflow runs; “Need attention” describes
  actionable source items. These are **not four additive buckets**. The precise contract is in
  batch 1; do not repurpose the dashboard's step-job counters.
- Start with bounded 30-second snapshot refreshes and visible freshness/error states. Do not
  introduce a new event bus, durable UI cache, or streaming protocol for this workspace.

## Existing implementation and ownership

These line references were inspected while preparing this plan; follow symbols if line numbers
move during implementation.

| Existing seam | Evidence | Reuse or extension |
| --- | --- | --- |
| Company settings department loader | `src/adapters/http/routes/ui_departments.rs` (`department_section`) | Keep management orchestration; separate workspace reads from editable forms |
| Existing department renderer | `src/adapters/http/pages/company_departments.rs:93-135` (`manages`, `manages_placement`, `assigns_roles`, `manages_members`) | Move these capability predicates into the application layer and use them from both renderers |
| Department visibility, management and detail | `src/application/use_cases/department.rs:369` (`managed_units`), `:410` (`visible_departments`), `:431` (`visible_department`), `:552` (`administration_history`) | Reuse; do not re-derive |
| Run inspection authority | `src/application/workflow/authorization.rs:250-269` (desk view + `ManagementTarget::Unit`) | Operational desk scope = readable desks whose department the reader manages |
| Spend and caps | `src/application/use_cases/company.rs:614` (`unit_budget_states`) | Read-only detail panel for managers |
| Department and roster types | `src/domain/entities/department.rs:29`, `:133`, `:142` | Add icon and avatar data; preserve parent/lead/desk semantics |
| Department SQL projections | `src/adapters/persistence/department.rs:52`, `:77`, `:1065` | Extend column mappings and batch principal reads |
| Work states / board scope | `src/application/workflow/reads.rs` (`RunStateName`, `RunFilter.department`); `src/application/workflow/board.rs:52` | Six real run states; top-level runs and current desk ownership |
| Run aggregation | `WorkflowReads::run_board_counts` (`src/adapters/persistence/workflow/reads.rs:549`, `board_reads.rs`) | Reuse its (state, desk) top-level counts with the completion cutoff; no new count SQL |
| Attention authority / source reads | `src/application/attention.rs:101` (`read_context`), `:132` (`list`); `src/adapters/persistence/attention.rs:97` (`ATTENTION_SQL`) | Reuse source eligibility and one-department narrowing; extend only the TeamWork entry rule |
| Application shell / rail | `src/adapters/http/pages/mailbox.rs:116`, `:1576`, `:1671` | Add one destination with the correct team/manager visibility |
| Avatar and icon rendering | `src/adapters/http/pages/layout.rs:633`; `src/adapters/http/pages/icon.rs:183` | Shared avatar fallback and inline icon registry |
| Activity evidence | `src/application/workflow/run_views.rs:70`; `src/adapters/persistence/workflow/run_views.rs:271` | Existing persisted events, not a newly invented activity log |
| Verification | `.github/workflows/ci.yml`; `scripts/check.sh`; `scripts/tests/*.mjs` | Existing Rust/database/browser gate patterns |

## Scope boundaries

This is a browsing and operations UI with its required read models and small icon metadata
change. It does not change workflow execution, desk access grants, department nesting limits,
lead reassignment behavior, scheduling, spend caps or their enforcement, or delegated
administration. Plan08 temporary goal units are integrated if that plan reaches main mid-phase. Settings remain administrative
actions using the existing mutations. “Review” navigates to the source-owned decision or problem
page; it is not a new approval implementation.

The sample global search, “02 / Organization map” eyebrow, “Illustrative data” footer, and
generated portrait assets are mockup scaffolding, not new production features. Use a meaningful
page title/breadcrumb, the real shell, and the directory's working department search. Map connectors
show department parentage; subordinate desk connectors show ownership and must be labeled as such.

## Completion

All three reference layouts must be recognizable with real data at a desktop viewport. Every
visible tab, filter, menu, zoom button, and link must work or have an explicit authorized empty
state. Nested organizations, missing leads/avatars, large lists, denied access, refresh failures,
and mobile/keyboard use must be covered. Batch 4 lists the evidence required before implementation
can be declared complete.

## Plan preparation checks — before implementation, 2026-11-16

| Check | Result |
| --- | --- |
| Python validation of relative Markdown links, code fences, required notices, and one startup-registry entry per plan document | PASS — five documents |
| Byte comparison of copied mockups against the supplied files | PASS — three images |
| `cargo fmt --all -- --check` | PASS |
| `git diff --check` | PASS |
| `trail check` | PASS — no applicable learning conflicts |

This is documentation and startup-warning registry metadata only. Application compilation,
migrations, database-backed suites, and browser acceptance were not run for plan preparation;
they remained required implementation gates in batch 4. At that point no implementation batch
was marked complete; the linked implementation records above contain the current status.

