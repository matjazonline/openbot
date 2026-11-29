# Batch 3 — Department detail and actions

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Depends on batches 1–2. Visual target: [Image 3](mockups/department-detail.png).

## Full page, not an enlarged inspector

“Open {department}” opens a real canonical department URL in the shared shell.
Render a Departments breadcrumb, distinctive department icon, name, charter/description,
lead avatar and role, member/agent/desk counts, and an authorized Settings menu.
Back to Departments preserves the prior map/directory view and filters using validated local
query state, never an arbitrary return URL.

The summary strip is **department-scoped** and labeled accordingly. For the Support fixture it
reads 18 Running, 4 Waiting, 3 Need attention, 42 Done today. Use the same metric contract and
period selection as the workspace. Never substitute the company totals on this page. Numbers
on the selected map card, directory row, inspector, and detail must agree for a stable dataset.

## Complete all five tabs

| Tab | Required behavior |
| --- | --- |
| Overview | Reference layout: attention panel and work preview on the left; About and Department desks on the right |
| Work | Paged top-level department runs, source statuses, desk and actual owner/agent where available; all six run-state filters plus an attention-items view |
| Members | Paged roster with lead role, Person/AI distinction, real avatar/initials, and existing administrative add/remove/lead actions |
| Desks | Paged owned desks (every `DepartmentDesk` of the visible department, as main's department view lists them) with correct address; open-desk link only where the reader can read the desk; settings entry for the department's managers even on desks they cannot read |
| Activity | Paged, authorized department workflow events from existing durable run history; clear empty state |

Tabs are URL-backed links and work on a direct load. Cursor state is scoped to tab/filter and resets
when either changes. Never render a decorative tab that does nothing.

### Overview

Match the reference's two-column proportions and section order:

1. Needs attention: up to three eligible items, native title, real responsibility label/avatar,
   age, and source-owned action label/destination. Badge is the full eligible count, not preview
   length. Include View all when more exist.
2. Work in progress: three recent Running/Waiting/Queued run previews, with title, actual
   agent/responsible actor when available, desk, state, and timestamp. The department lead is
   not automatically the owner of every work item. Show “Unassigned” or “Multiple agents” when
   that is the truth rather than inventing a single assignee.
3. About: charter, visible parent, lead, membership counts, bounded avatar stack, View members.
   A hidden parent is unnamed (“Parent unavailable”); the root has no parent and says so.
4. Department desks: up to three owned desks with name, purpose, and navigation (open link only
   for readable desks).
   View all / Manage desks lead to the corresponding permitted detail section.

“Review” is navigation to the existing authorized decision/reconciliation/problem screen.
Use `AttentionItem.href` only after its application checks. If no actionable page exists, show
the item's real next-action information with an explicit unavailable destination; do not create
a dead button or approve from a GET. Do not bypass version, expiry, reviewer, or source ownership
checks by implementing a second review form here.

### Work

Reuse workflow run summaries/links and source-native status labels. Extend read methods for a
bounded department page only when required; no per-row run-detail fan-out. Exclude child runs from
the parent list; retain the existing child drill-down. Include queued, failed, cancelled, and
completed views so work omitted by the four headline indicators remains discoverable.

Keep attention items distinguishable from runs: an attention filter/list uses the source identity
and queue policy, not a fabricated run state named Attention. Counts and preview limits remain
separate. Readers who inspect none of the department's desks (plain members, ancestor leads
without desk grants) receive their authorized My work link/restricted panel instead of a new way
into run views.

### Members and settings

Reuse the current member/lead mutation use cases, forms, field validation, and CSRF/Origin
protection. Members are managed by the department's manager; the lead is assigned by the parent's
manager; the root's people by the owner and its roles by the owner (Administration table).
Department lead may be a person or agent, may not be a member, and may be absent. An agent lead
coordinates work but administers nothing.
Render its role separately when needed; do not silently add it to the roster or total.

The settings menu includes Edit department (including icon), Manage members, Manage roles,
Configure desks and Spend caps, each shown only under its Administration-table rule.
Route to existing management forms or mount the existing form component in a dedicated settings
region with a typed department context. Use one write path. Preserve current lead-change refusals
for incompatible bindings and show the existing actionable error on the appropriate form.

Inputs are disabled only while their accepted write is pending; show Saving/Adding/Removing
feedback and restore controls on failure. On success reconcile the detail, membership counts,
lead/avatar, map/directory summary, and inspector through the common read model. A later read
may reflect the change if the workspace is not currently mounted.

### Desks

List actual `DepartmentDesk` records with the known own-desk marker — all owned desks, so the
tab agrees with the card's desk count — resolving reader access before generating open links.
A manager may configure a desk they cannot read (Administration table); show Configure without
an open link there. Distinguish open mailbox/work from desk settings. An agent member's own
desk is not a department-owned desk unless ownership says so.

“Configure desks” reaches the existing channel management UI; honor its authority. Parent/child
department access grants, members-only behavior, and lead-controlled workflows are unchanged.
No new desk ownership, access, or provisioning protocol is introduced by displaying the panel.

### Activity

Extend the owning workflow read projection to page existing `workflow_run_events` through the
department's current owned desks and existing visibility policy. Do not fetch every run then
its events. Use stable ordering/cursor keys including timestamp, run id, and event sequence.
Render safe event summaries and source links, not raw event payloads/provider content.

Scope is workflow activity, not a promise of a complete department audit log. Label it accordingly.
Do not manufacture events from `updated_at` differences or introduce a new event store.
Honor existing retention; show no retained activity when empty. Workflow activity covers the
inspectable desks only. Beside it, managers of the department see its existing **Recent
administration** history (`DepartmentUseCases::administration_history`, last ten events, append-only)
rendered read-only; do not re-read or page that table separately.

### Spend (user decision 2026-11-21)

On Overview, a manager of the department sees a read-only Spend panel: each period's cap, counted
spend and remainder from `CompanyUseCases::unit_budget_states`, labelled “Counted for this
department and everything below it (UTC day / month)”, unpriced tokens shown as such, and a link to
the existing caps form on the department settings page. Non-managers get no panel and no figures.
The panel does not use the workspace's completion window.

## Responsive and live behavior

At desktop widths preserve the reference's two-column overview; at smaller widths stack attention
and work before About/desks. Keep useful action targets, table labels, and local overflow.
The same 30-second read refresh/freshness rules from batch 2 apply to read-only regions. Do not
erase member forms, activity scroll position/cursors, expanded details, or keyboard focus.

Changes in department visibility or deletion during a refresh remove protected content and show
the established not-found/restricted state. Never keep sensitive last-known content after a
confirmed authorization revocation; this differs from retaining data during a transient network
failure.

## Focused proof

Under `department_workspace_`, test:

- Direct loads and tab URLs; selected context in all links; company/department mismatch refusal;
  ordinary member restrictions and hidden-parent/desk cases.
- Overview totals matching workspace totals; real action destinations; null attention href;
  queues with multiple items per run; missing/multiple actual owners.
- People and AI leads, no lead, lead not a member, avatar fallback, member totals and paging;
  successful and refused administrative changes using the original service rules.
- Paged Work/Members/Desks/Activity, all run states, activity retention and stable cursors.
- No raw inbound HTML, forged return URL, unsafe icon/portrait URL, or identifier leakage.

Extend the browser fixture suite to walk Map → inspector → Open department → every tab →
settings destination → Back, and Directory → detail. Cover successful/failed form feedback,
focus retention during polls, mobile stacking, and authorization revocation.

```sh
SQLX_OFFLINE=true TEST_DATABASE_URL="$UI_DEPARTMENT_TEST_DATABASE_URL" cargo test --locked --offline --lib department_workspace_
SQLX_OFFLINE=true TEST_DATABASE_URL="$UI_DEPARTMENT_TEST_DATABASE_URL" cargo test --locked --offline --lib department_ui_
SQLX_OFFLINE=true TEST_DATABASE_URL="$UI_DEPARTMENT_TEST_DATABASE_URL" cargo test --locked --offline --lib department_views_
node --test scripts/tests/departments-browser.mjs
```

Run SQLx prepare and the relevant database-backed filters after any changed query, even when
runtime query strings produce no offline-cache diff.

