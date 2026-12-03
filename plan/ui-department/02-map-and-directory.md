# Batch 2 — Map and directory workspace

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Depends on batch 1. Visual targets: [map](mockups/map.png) and [directory](mockups/directory.png).

## Routes, shell, and shared state

Add a dedicated `UiSection::Departments` rail destination for company team members.
Use the established UI auth/session/security middleware and `ui_shell`, not a new frontend app.

Proposed canonical page routes:

| Route | Behavior |
| --- | --- |
| `/ui/departments?company_id={company}&view=map` | Default organization map |
| `/ui/departments?company_id={company}&view=directory` | Directory |
| Same route with `department_id={department}` | Select the shared inspector |
| `/ui/departments/{department}?company_id={company}&tab=overview` | Full detail (batch 3) |

Carry `window`, `q`, `sort`, and pagination parameters as appropriate. Accept only known values;
reject malformed/foreign selections. Omitted view defaults to Map. Preserve explicit selection
when switching Map/Directory. With no selection, use the first visible department in stable tree
order; with none, render the empty state. Company switching drops department ids and cursors.

Implement scoped HTML fragment routes only where htmx needs them. Full URLs must render a complete
page without requiring a prior visit. Use existing navigation helpers so old page streams and
timers are cleaned up. Keep the form-backed company Departments tab as the management surface;
this is reuse of an existing workflow, not a compatibility redirect or dual data model.

Use small source modules for workspace layout, summary, cards, directory, inspector, and map
behavior under the existing pages/routes organization. Keep business data shaping out of renderers.
If adding shared behavior, use the existing delegated JavaScript assembly rather than inline
event handlers or a separate framework.

## Shared header and inspector

Match the screenshots' large Departments title, brief subtitle, period/freshness controls,
four-part horizontal summary strip, and Map/Directory tabs. The summary is company-scoped even
when a department is selected or the directory is searched. Label it “Work on department desks”
and, when desk grants or management narrow it, “Work on desks you can inspect”. A plain member,
who inspects no desk, sees the restricted state instead of numbers.

The inspector is one component shared by both views: department icon/name, manager-only settings
button, charter, lead avatar/name/kind, people/agent counts, Work/Members/Desks tabs, scoped metric
row, and “Open {department}” link. Work shows at most three current items with source-native
status/owner labels; Members and Desks show their bounded previews and real “View all” links.

Selecting a card/row updates selection and the inspector but does not navigate to detail.
“View work” opens that department's Work detail tab; “Open {department}” opens Overview.
All links preserve company and time window. For readers who inspect none of its desks, replace manager-only
work previews/metrics with the restricted state from batch 1; do not display dead Review links.

Use text escaping and attribute/URL escaping for names, charter, avatar URLs, labels, and
parameters. Labels remain safe even for names containing quotes, HTML, emoji, or long words.

## Map view

Render the root department as the top (company) node, real nested departments, and the selected department's
owned desk chips. Distinct department icons, lead avatars, counts, and individual three-dot
settings buttons are required, including a selected outline independent of status color.

- Build the hierarchy from the real authorized parent edges. Respect all existing eight supported
  levels; never assume the image's single row of four departments.
- Use semantic HTML cards and a small native SVG connector layer. CSS lays out tree groups;
  a local ResizeObserver can measure card anchors for connector positions. No graph-engine
  dependency, canvas-only text, persisted coordinates, or drag-to-reparent.
- Department-to-department lines represent parentage. Desk chips are a distinct owned-desk group,
  not child departments; use envelope icons and an ownership label/legend.
- Keep native scroll available for panning. Provide keyboard-operable Zoom in, Zoom out, and Fit.
  Use a fixed 50–150% zoom range in 25% steps; Fit uses the content bounds within that range.
  If the tree is still wider, keep scrolling and a visible selected-card reveal action.
- Support branch expand/collapse and explicit server-bounded subtree loading for larger trees.
  Show omitted-node affordances; never silently clip a department at the 100-node cap.
- A company with only its root still shows the root node, the company summary and a clear
  “No child departments yet” state, with New department only for root managers. No fake
  department or placeholder work.
- The root node's menu is the root department's own (edit name/charter/icon for root managers,
  members for company administrators, roles for the owner) plus Company settings for the owner.
  Every department node's settings menu is scoped to its own id.
- Departments whose parent the reader cannot see render in a “Parent unavailable” group below the
  root with no connector (batch 1 §1).

Cards must be focusable through actual links/buttons; do not nest buttons inside an all-card link.
Selection, settings, expand/collapse, and View work have separate click/keyboard targets. Avoid
an incomplete ARIA tree implementation; semantic lists/headings/buttons are sufficient.

## Directory view

Use the screenshot's search/sort toolbar and table with Department, Lead, Team, Work, and settings
columns. Include icons, real lead avatars, Person/AI labels, separate membership counts, selected
row treatment, and one menu button per row.

Provide stable Default (tree order), Name, and Needs attention sorts; tie-break by id. Default
includes parent labels/indentation where useful. Search is case-insensitive across department name
and slug, has a clear button, and is sent to the server with a short debounce and a submit fallback.
Search does not change summary scope. If the selected department is filtered out, retain the
inspector and say “Selected department is outside this filter” with a clear-filter action.

Default to 50 rows and return a next cursor; resetting search or sort resets pagination. Sorting
by attention is manager-only. Render no-results separately from no departments and read failures.
On narrow screens use stacked labeled rows or a local horizontal table scroller, never body-wide
overflow.

## Settings and refresh behavior

A department's three-dot menu exposes Edit department, Manage members, Manage roles, Configure
desks and Spend caps only when permitted by the Administration table in `docs/departments.md`,
through the application `DepartmentCapabilities` (batch 1 §1): edit/roles by the parent's manager
(root: as stated above), members/desks/caps by the department's manager. A reader with none of
them gets no menu button. Link to the existing department form/section or the batch-3 member/desk management
entry points; add stable anchors where necessary. Icon selection belongs in the department
edit/create form. No duplicate write handlers, inline reparenting, or new destructive menu action.

Menus use accessible buttons with department-specific names, expanded state, sensible focus,
Escape/outside dismissal, and focus restoration. Menus must not be clipped by map scrolling or
table containers.

Refresh read-only data every 30 seconds while the document is visible, plus explicit Refresh and
immediate refresh after a successful local change. Pause the timer when hidden; reconcile on
return. Render the actual last successful fetch time. Errors retain prior data with a “Could not
refresh” state and Retry; an initial failure shows an error, never fabricated zeroes.

Polling must not replace focused controls, open menus, unsaved settings forms, map pan/zoom,
expanded branches, or search input. Use shared request scoping and `hx-sync=...:replace` for
competing reads, plus a scope/generation check before applying responses to reused targets.
An old department/company/view response must not overwrite newer selection. Accepted writes are
never aborted by read synchronization. Show local loading and `aria-busy` feedback.

## Focused proof

Add page/route tests under the `department_workspace_` prefix for real URL state, auth, empty and
restricted views, selected inspector/tab consistency, escaping, icon/avatar fallback, member
counts, explicit cap/pagination states, and working settings destinations.

Add a fixture-driven Playwright/Node test following the repository's existing browser scripts,
proposed at `scripts/tests/departments-browser.mjs`. Cover map selection, nested tree layout,
zoom/Fit, keyboard navigation, menu focus, directory search/sort/paging, Back/Forward, and
two competing selection requests completing in reverse order. Include a late poll after a
company change and cleanup after leaving the workspace. Assert no duplicate timers/listeners.

```sh
npm run build:css
SQLX_OFFLINE=true TEST_DATABASE_URL="$UI_DEPARTMENT_TEST_DATABASE_URL" cargo test --locked --offline --lib department_workspace_
node --test scripts/tests/departments-browser.mjs
node --test scripts/tests/sse-navigation.mjs
cargo fmt --all -- --check
```

The new browser script must consume real server-rendered fixture markup, not a separate hand-built
HTML approximation. Record the fixture-export command and environment alongside its tests.

