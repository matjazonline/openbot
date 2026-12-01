# Reviewer findings — ui-department phase ws2

Owner: Reviewer B. One section per finding; resolution history is appended, never rewritten.
Common context for the `UI-DEP-WS2-D1-F*` entries: 2026-11-21 · workflow
`implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) · review [REVIEW.md](REVIEW.md) · batch D1 ·
stage architecture gate · round note `UI-DEP-WS2-D1-R1` in
[agent-review-notes.md](agent-review-notes.md) · reviewer claude-fable-5-2, effort as launched
(requested medium; not independently observable) · phase `ws2` · worktree
`/Users/mac02/orca/workspaces/openbot/ui-departments-2` · HEAD `a1cdb2d5` · decision
`UI-DEP-WS2-D1` revision 1 · digest at start `3f317815…04cd`.
All four originate in the gated decision / re-baselined plan text; no implementation exists.

## UI-DEP-WS2-D1-F1 — The manager attention entry does not say where its authority is enforced

- **Classification:** actionable defect · medium · security / architecture.
- **Evidence:** Decision item 5 and `01-read-models-and-authority.md` "Attention for managers" add
  "a named entry beside `AttentionUseCases::list`" that reads TeamWork "for inspectable desks
  only". Item 2 makes the new `department_workspace` module the place that computes inspectable
  desks. Neither says which of the two decides the desk set the entry (and the new grouped count
  on `AttentionPersistence`) runs with. `AttentionQuery.visible_channel_ids` is the only
  authorization the SQL applies (`src/adapters/persistence/attention.rs:97-389`: every branch is
  `channel_id = ANY($2) OR ($15 …) OR (… $14)`), and main's `list` is safe only because it derives
  that slice itself from `read_context` behind the `administers_company()` check
  (`src/application/attention.rs:132-181`). An entry that accepts desk ids, a managed set or a
  department from its caller would make TeamWork for arbitrary desks reachable by any future
  caller, and a second derivation of "readable ∩ managed" inside the workspace module is a second
  copy of an authorization rule (`src/AGENTS.md` "One decision, one place").
  Also unspecified: the value of `AttentionQuery.manager` for a non-admin manager. It gates only
  hrefs (`attention.rs:471-480`), and its doc comment says "owner or admin"; item 5's "keep the
  source href" implies `true` but that is a second meaning for the flag.
- **Required:** state in D1 that (1) the entry takes only viewer, company and an optional
  department, derives readable desks from `read_context` and the managed set from the existing
  `managed_units` (`ParticipantPersistence` already exposes it — `channel.rs:301-309` uses it this
  way), intersects them itself, and refuses when the managed set is empty; (2) the same single
  inspectable-desk derivation feeds run metrics, attention list, attention count and activity, and
  is the function AC2's `authorize(Inspect)` equality test targets; (3) the grouped count is
  reachable only through that entry; (4) how hrefs are decided for a manager (explicit value or a
  replacement for the flag).
- **Instruction lesson:** observation — a gate decision that widens an authorization rule named
  the rule but not its enforcement point. Candidate: "for a new or widened authority rule, the
  gate text names the function that derives the authorized set and states that no caller supplies
  it". Scope: architecture-gate decisions in this workflow.
- **Resolution history:** 2026-11-21 open.
  2026-11-21 recheck `UI-DEP-WS2-D1-R2` (decision revision 2, digest `52a18e8d…33c1`): **fixed in the decision text**. Revision 2 names one derivation (`DepartmentWorkspace::scope`, scope type constructible only inside the module), no caller-supplied desk list, the entry `managed_team_work` deriving the same intersection through a shared helper and refusing a reader with no managed department, the grouped count reachable only through it, `manager = administers_company()` and delivery hrefs nulled for non-admins. Implementation is to be checked in the B1 review.

## UI-DEP-WS2-D1-F2 — AC2/AC4 do not name the cases that distinguish the manager rule, and "count == list" ignores the list's working-set bound

- **Classification:** actionable defect · low · verification.
- **Evidence:**
  1. Desk grants run one step both ways (`docs/departments.md` "Members and Public": the lead of
     each direct child department gets `view` on the parent's desks). A child lead therefore
     *reads* the parent department's desks without managing them. That is the case that tells
     "readable ∩ managed" from "readable"; AC4 says only "child lead subtree only" and the plan's
     proof list names only the opposite case (grandparent lead without a view grant).
  2. For a non-admin manager, company-associated and direct-address items must be absent even
     when `principal_direct_can_view` is true for them; AC4 does not assert it (AC3 asserts it for
     runs only).
  3. `list_attention` examines at most `AttentionQuery::MAX_WORKING_SET` = 1000 rows and reports
     `truncated` (`attention.rs:451-496`, `domain/entities/attention.rs:269`); the planned grouped
     count is exact. "Count equals the listed set" (item 5 invariant, AC4) is true only below the
     bound, and the decision does not say what the badge and the list show above it.
  4. Item 5 promises per-kind destinations ("nulls the rest with next-action text") but AC4 has
     no assertion for it; `/ui/deliveries` is company administration
     (`routes/ui_deliveries.rs:145`, `load_managed_company`), so at least `delivery_failure` must
     be null for a non-admin manager.
  5. "Summary == Σ cards" is asserted under AC3 (runs); the attention count needs the same.
- **Required:** add these cases and assertions to AC2/AC4 (and the attention half of the Σ
  assertion), and state the count/list relation at the working-set bound.
- **Instruction lesson:** the verification-contract reference already asks for discriminating
  cases; no new instruction supported.
- **Resolution history:** 2026-11-21 open.
  2026-11-21 recheck `UI-DEP-WS2-D1-R2`: **fixed in the mapping**. Cases (i)–(v) added to AC2/AC3/AC4, including the exact count against a truncated list. Still planned / NOT EXERCISED until B1.

## UI-DEP-WS2-D1-F3 — Desk listing scope is left contradictory, and one reading contradicts main

- **Classification:** actionable defect · low · requirements.
- **Evidence:** `03-department-detail.md` tab table says Desks is "Paged readable owned desks";
  the same document's Desks section says "List actual `DepartmentDesk` records … resolving reader
  access before generating links"; `01` §1 says "only readable desk links"; decision item 2 says
  only "paged … desks" and "structural batch summaries" with desk counts. On main,
  `department_view` returns every desk a visible department owns to anyone who may see the
  department (`src/application/use_cases/department.rs:523-546`), and the desk workspace lists
  every desk of a managed department whether or not the manager can read it
  (`src/application/use_cases/channel.rs:319-335`), because managing grants configuration, not
  conversation access (`docs/departments.md` Administration). Under the "readable only" reading a
  lead who manages a members-only desk without a view grant loses its Configure entry on the
  Desks tab, and the card's structural desk count disagrees with the tab.
- **Required:** decide in D1 and align 03: which desks the Desks tab, the inspector preview and
  the desk count cover (all owned desks of a visible department, as main shows them, is the
  reading consistent with main), with the open link only when readable and the settings link only
  when managed; operational numbers stay on inspectable desks.
- **Instruction lesson:** cause unknown (re-baseline left two older phrasings side by side).
- **Resolution history:** 2026-11-21 open.
  2026-11-21 recheck `UI-DEP-WS2-D1-R2`: **fixed**. Revision 2 and `03-department-detail.md` (tab table, Overview item 4, Desks section) list every owned desk of a visible department, open link only when readable, Configure for managers on unreadable desks; consistent with 01 §1 and main.

## UI-DEP-WS2-D1-F4 — Optional: icon inventory and record housekeeping

- **Classification:** optional suggestion · low · requirements / records.
- **Evidence:** The producer/consumer inventory is otherwise confirmed (see the round note). Not
  listed: (a) `docs/departments.md` "What a department holds" and the JSON API rows for
  `POST`/`PATCH /departments` — `04` lists the documentation topics to update and omits the icon
  field; (b) test `Department { … }` literals outside the 13 INSERT helpers
  (`pages/department_ui_tests.rs`, `pages/dashboard.rs:1859`, `pages/attention.rs:459`,
  `use_cases/thread/tests.rs:2875`) and roughly 80 `DepartmentWrite { … }` literals without
  `..Default::default()` — compiler-enumerated, but they size the change; (c) Plan08 edits the
  same init schema and attention SQL concurrently. Separately, `HANDOFF.md` still cites
  coordination revision 1 and a visible-set definition ("plus the department of each readable
  desk") that D1 correctly does not use for structure.
- **Resolution history:** 2026-11-21 open (optional).
  2026-11-21 recheck `UI-DEP-WS2-D1-R2`: **fixed** (optional). Inventory extended to the docs rows and test literals; HANDOFF now cites coordination revision 2 and the `visible_departments` definition.

## UI-DEP-WS2-D1-F5 — Optional: the reused board count has no slow-read signal on this path

- **Classification:** optional suggestion · low · performance.
- **Evidence:** `run_board_counts` materializes every open top-level run plus every top-level run
  finished since the cutoff for the whole company (`board_reads.rs:95-121`); its only slow-read
  evidence is the `Workflow run board is slow` trace in the board route
  (`routes/workflows/board.rs:165-196`), which the workspace does not pass through. The workspace
  calls it on a 30-second refresh, up to a 30-day cutoff, and discards the failed/cancelled rows.
  `src/adapters/persistence/AGENTS.md` ("Change performance only from production evidence") asks
  for a duration metric or threshold log where optimization is deferred.
- **Suggested:** a duration/working-set log on the workspace snapshot read, and the EXPLAIN
  evidence 01 §4 already requires taken at the 30-day window.
- **Resolution history:** 2026-11-21 open (optional).
  2026-11-21 recheck `UI-DEP-WS2-D1-R2`: **adopted** (optional). Per-phase timings with a warning at 500 ms, matching `RUN_BOARD_QUERY_WARN_THRESHOLD` (`routes/workflows/board.rs:23`), and EXPLAIN evidence in B1.

---

Common context for the `UI-DEP-WS2-B1-F*` entries: 2026-11-22 · workflow
`implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) · review [REVIEW.md](REVIEW.md) · batch B1
(read models and authority) · stage batch review · round note `UI-DEP-WS2-B1-R1` in
[agent-review-notes.md](agent-review-notes.md) · reviewer claude-fable-5-2, effort requested medium
(not observable) · phase `ws2` · worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2` ·
HEAD `a1cdb2d5` · digest `a820db65fd585ab6f8ac2df75bc02646d77d81c0d85b301ba58a4ab8845c47d5` ·
gated decision `UI-DEP-WS2-D1` revision 2. All are implementation or verification defects; none
originates in the gated decision.

## UI-DEP-WS2-B1-F1 — Decision and escalation links are enabled for non-admin managers without the test the gate requires

- **Classification:** actionable defect · medium · requirements / security.
- **Evidence:** D1 revision 2 (F1 amendment): "A link may be enabled for a kind only with a test
  showing its destination opens for a non-root lead." `AttentionUseCases::managed_team_work`
  (`src/application/attention.rs`) nulls only `DeliveryFailure`; persistence keeps
  `Decision` and `EscalationDecision` hrefs whatever `manager` is
  (`src/adapters/persistence/attention.rs`, `attention_page`). No test lists a decision or an
  escalation for a lead, and none opens `read_decision` / `read_escalation` as a non-root lead who
  is neither reviewer nor recipient (`grep` of `department_workspace_tests.rs` finds no decision,
  escalation or binding-refusal fixture). The team view lists decisions "whoever reviews it", so
  this is exactly the reader main never linked from here before. Binding-refusal nulling for a
  non-admin is likewise unasserted; only run failure and delivery failure are.
- **Required:** for each of the two kinds, either a database-backed test in which a child lead
  (non-reviewer, non-recipient) gets the item from `managed_team_work` on an inspectable desk and
  the destination read succeeds, or null the link like the others. Add the binding-refusal
  assertion.
- **Instruction lesson:** observation — a condition written into a gate amendment was not carried
  into the acceptance mapping, so nothing tracked it. Candidate: every "only with a test" clause
  in a gate becomes its own mapping row. Scope: this workflow's TASK mapping.
- **Resolution history:** 2026-11-22 open.
  2026-11-22 recheck `UI-DEP-WS2-B1-R2` (digest `f71d7da9…2cd8`): **fixed**. `managed_team_work` clears every item's link for a non-administrator, so no kind is enabled and the gate's test condition has nothing to cover; asserted for a lead's items in `department_workspace_attention_counts_match_items_and_follow_inspection` (kind-independent loop). Consequence recorded as `UI-DEP-WS2-B1-F6`.

## UI-DEP-WS2-B1-F2 — The work preview is not the most recent open work once a state holds more than 50 runs

- **Classification:** actionable defect · low to medium · correctness.
- **Evidence:** `DepartmentWorkspace::work_preview` (`src/application/department_workspace/mod.rs`)
  calls `run_board_cards` and sorts the result newest first. That read returns each open column
  **oldest first**, cut at `BOARD_COLUMN_CAP + 1` = 51 (`board_reads.rs`, `ORDER BY created_at, id
  LIMIT`), so with more than 51 queued, running or waiting runs on the department's inspectable
  desks the newest are never read and the preview shows the newest of the oldest 51. The doc
  comment and plan 03 ("three recent Running/Waiting/Queued run previews") say otherwise. The
  only test has five runs. The call also reads the three finished columns of the window and
  populates role views for up to 306 rows to show three.
- **Required:** a read that orders newest first and limits in SQL over the inspectable desks (or
  state and document a different order), with a test above the column cap.
- **Instruction lesson:** inherited ordering and cap of a reused read were not listed among its
  obligations; the verification-contract reference already asks for that. No new instruction.
- **Resolution history:** 2026-11-22 open.
  2026-11-22 recheck `UI-DEP-WS2-B1-R2` (digest `f71d7da9…2cd8`): **fixed**. `work_preview` reads `list_runs` with `lineage: TopLevel`, the department, `channels` = inspectable desks and `open`; newest first, limited in SQL. `department_workspace_paging_work_preview_is_newest_above_the_board_column_cap` (52 queued) compares with the SQL newest three. `RunFilter`'s two production producers (`ui/runs/mod.rs`, `bindings.rs`) pass `None`/`false`, the only consumer is `push_run_page`, and an empty channel list matches nothing; author's `ui::runs` 28, `run_filter_tests` 7, `run_lineage_tests` 5, `workflow::reads::tests` 6 logs inspected.

## UI-DEP-WS2-B1-F3 — Promised and plan-listed cases are marked PASS but not exercised

- **Classification:** actionable defect · low · verification.
- **Evidence:** the B1 results mapping marks AC3–AC5 PASS and the manifest declares two NOT
  EXERCISED items. Not exercised and not declared:
  1. D1 r2 F2 (iii): a fixture above a lowered working set showing the count exact while the list
     reports `truncated` — absent (no `truncated` in the new tests).
  2. D1 r2 F2 (ii): direct-address attention items and runs absent for a manager — no
     principal-address fixture; only company-associated work is covered.
  3. AC3 as planned: child runs excluded — no child run in the metrics test; no stand-in named.
  4. AC5 "members/desks paged without dup/omit": only members are walked; `desk_page`'s
     continuation predicate `(NOT own, slug, id) > (…)` never runs with a cursor (one desk, one
     page).
  5. Plan 01 focused proof, avatar and lead cases: agent lead, avatar present / missing /
     unparseable, lead also a member, one principal in several departments. Only "lead need not
     be a member" is asserted; the new `avatar` mapping has no test.
  6. Plan 01: several attention items on one run and identical titles with different identities.
  7. Plan 01: a second tenant; the only foreign id tried is a random department uuid.
- **Required:** tests for 1–5 (4 and 5 are new SQL and mapping), and either tests or explicit NOT
  EXERCISED entries with stand-in and what it leaves unproved for 6–7; correct the mapping.
  The author's declared gap (desk-bound retried run) is accepted as declared: the workspace adds
  only a state-to-field mapping over `run_board_counts`, and main's
  `run_finished_at_clears_on_retry_and_restamps_later` covers the state and timestamp.
- **Instruction lesson:** none new.
- **Resolution history:** 2026-11-22 open.
  2026-11-22 recheck `UI-DEP-WS2-B1-R2` (digest `f71d7da9…2cd8`): **fixed**. Items 1–5 and 7 now have tests (truncated list with exact count through the production query; principal-associated run and failure excluded; lineage child not counted; three desks walked with limit 1; roster test for agent lead, avatars present/NULL/refused, lead-member, shared principal; foreign company and root not found). Item 6 is declared NOT EXERCISED with a stand-in and what it leaves unproved; accepted.

## UI-DEP-WS2-B1-F4 — The company summary is restricted where the cards show an honest zero

- **Classification:** actionable defect · low · correctness.
- **Evidence:** `build_card` gives a manager of a deskless department zero metrics (the author's
  refinement of D1 item 2, which the reviewer accepts). `listing` still computes
  `total = scope.operational().then(..)`, i.e. only when some desk is inspectable, and refuses the
  attention sort on the same test. An owner whose company has no desks yet (a root-only company:
  the root gets no desk of its own, as the fixture note in `Org::new` records) therefore sees the
  root card at zero and the summary in the restricted state. Plan 02 requires that company to show
  "the company summary".
- **Required:** derive the summary's presence from the same rule as the cards (some card has
  metrics), with a test for the deskless company and for an ancestor lead without grants, who
  stays restricted.
- **Resolution history:** 2026-11-22 open.
  2026-11-22 recheck `UI-DEP-WS2-B1-R2` (digest `f71d7da9…2cd8`): **fixed**. `has_numbers` applies the cards' rule; tested for a root-only company (card and summary zero) and a lead whose only department's desk they cannot inspect (both restricted).

## UI-DEP-WS2-B1-F5 — Optional: smaller observations

- **Classification:** optional suggestion · low.
- **Evidence:** (a) only `listing` logs a slow read, and it folds attention into `counts`;
  `snapshot`, which the inspector polls, records nothing (D1 r2 F5 named the snapshot and three
  phases). (b) the inspection is derived up to three times per request (`scope`,
  `managed_team_work_counts`, `managed_team_work`), each loading every channel of the company; the
  results are intersected with the scope, so this is cost, not exposure. (c) `build_card` falls
  back to zero people/agents/desks when a summary row is missing instead of failing. (d) the Work
  page and Activity reads (cursor variants exist, reads do not) are deferred without a line in
  TASK saying to which batch. (e) `department_workspace_attention_count_query_plan` runs a
  database-wide `ANALYZE` on the shared test database. (f) `attention_page`'s comment says a
  department whose desks the reader does not inspect is refused; a managed one returns an empty
  page.
- **Resolution history:** 2026-11-22 open (optional).
  2026-11-22 recheck `UI-DEP-WS2-B1-R2` (digest `f71d7da9…2cd8`): (a), (c), (e), (f) adopted and seen in the code; (b) declined with reason (cost only, to be measured in B4); (d) recorded as B3. Closed.

## UI-DEP-WS2-B1-F6 — Optional: a non-admin manager's attention items now have no destination at all

- **Context:** 2026-11-22 · round `UI-DEP-WS2-B1-R2` (correction recheck) · digest
  `f71d7da91f5a62b1d6b30fb461fd6c5be9b0078fbe16681a6e8beca01b632cd8` · otherwise as the B1 entries.
- **Classification:** optional suggestion · low · requirements (product consequence of the F1 fix).
- **Evidence:** `AttentionUseCases::managed_team_work` clears every link for a non-administrator.
  This satisfies gate D1 r2, but a lead who sees their subtree's attention (the user's decision of
  2026-11-21) can act on none of it from the workspace. The stated reason — a decision page needs
  the reviewer, an escalation page the recipient — is the author's reading, not tested; the
  reviewer did not establish it either. The comment above `managed_team_work` still lists only
  run, binding and delivery pages. Separately, the first correction run's failing log was
  overwritten by the passing rerun, so the R2 manifest retains no FAIL entry; the failure text is
  in TASK.md only.
- **Suggested:** in B3, test what a non-reviewing lead gets on the decision and escalation pages
  and enable those links if they open; tell the user the current behaviour either way. Write
  failing runs to their own log file.
- **Resolution history:** 2026-11-22 open (optional).
  2026-11-29 round `UI-DEP-WS2-B5-R1` (digest `d1c8e7b2…7db7`): **resolved for decisions** by the user's decision of 2026-11-29. `managed_team_work` keeps a non-administrator's link on `Decision` items only. The reviewer traced the page's authorization independently: `decisions::page` → `read_decision` → `lock_decision` → `authorize_reviewer_on` (a company member with a person principal) and `authorize_run_association` → `authorize_channel` (public desk, the owner, or a `view` grant by department membership or with a verified email) — the same rule as `Channel::viewer_access`, from which the inspectable desks are derived, so every listed decision's page opens for the manager; company and direct-address decisions are not listed. A read takes the viewer path for every subject kind, payload is projected by the viewer's level (`visibility::project_on`), and `can_submit` needs the reviewer. `department_workspace_live_a_lead_opens_a_decision_on_a_managed_desk` passed in the reviewer's run and fails with the link forced off (author's log). Escalation links stay off, untraced. The overwritten-log part is addressed by per-round names.
  2026-11-29 round `UI-DEP-WS2-B6-R1` (HEAD `b1540d4b`, digest `82992b78…4d5c`): **resolved for escalations too**. `managed_team_work` keeps `Decision` and `EscalationDecision` links for a non-administrator. Traced by the reviewer: `escalations::page` → `read_escalation` → `read_prelocked_on` → `scope_access_on`, which applies `authorize_reviewer_on` and `authorize_association` to the case's association, taken as `COALESCE(run.…, refusal.…)` for desk, principal and thread — the same expression the attention SQL filters by `$2`; company and direct cases are not listed (`$14`, `$15` false). A non-recipient, non-privileged reader gets `can_acknowledge`, `can_reassign` false, no assignment options and no cancel revision. Test `department_workspace_attention_links_an_escalation_for_a_lead` passed in the reviewer's run and fails with the kind removed (author's log). Finding closed.

## UI-DEP-WS2-B1-F7 — With archived units, the company summary counts work that no card shows

- **Context:** 2026-11-28 · workflow `implement-opus-reviewed-2_4` · [TASK.md](TASK.md)
  (`UI-DEP-WS2-M1`, decision M1-a) · [REVIEW.md](REVIEW.md) · batch B1, affected recheck after
  the merge of main · round `UI-DEP-WS2-B1-R3` · reviewer claude-fable-5-2, effort requested
  medium (not observable) · phase `ws2` · worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2` · HEAD `84746971` · digest
  `98763282b5a7b354f0f928f5e79853c59d5e65f890b5fafb72d9fbfe5cd34579` · coordination revision 3.
- **Classification:** actionable defect · medium · correctness (interaction of decision M1-a with
  Plan08; not a merge-resolution error and not a defect of gate D1).
- **Evidence:** `DepartmentWorkspace::scope` reads `visible_departments(…, ArchivedUnits::Exclude)`
  (`src/application/department_workspace/mod.rs:270`), so an archived unit has no card. The
  inspectable set is unchanged: an archived unit's desks stay readable under their grants
  (`docs/departments.md` "Archive"), and `unit_management_role` in the init schema still returns
  a role for the owner, a root admin and the lead of any *active* ancestor. `metrics` therefore
  keeps an entry for the archived department, and `listing` sums `metrics.values()` into `total`
  (`mod.rs:303-309`). Open runs cannot exist there, but succeeded runs inside the window (up to
  30 days) and attention items (failed runs of the last 7 days, dead deliveries, refusals,
  escalations) can. Consequences:
  1. summary ≠ Σ visible cards, the invariant of README, 01 §3 and D1 item 4;
  2. the summary's attention count includes items the workspace offers no department page for
     (`attention_page` refuses an archived department as not found), while
     `managed_team_work(None)` still lists them;
  3. `scope.operational()` / `has_numbers` can be true, and the attention sort allowed, for a
     reader whose only inspectable desks are archived units'.
  No test has an archived unit (`grep archiv` in the workspace tests finds nothing), so the
  16 passing `department_workspace_` tests do not reach this.
- **Required:** one rule for archived units' work, applied where the scope is built so metrics,
  attention count, attention list, previews and `has_numbers` agree — either leave archived
  units' desks out of the workspace's operational scope, or show the remainder as an explicit
  labelled group. Add a test: archive a unit that has a succeeded run in the window and a failed
  run, then assert summary == Σ cards and the chosen treatment. The Inspect-equality test
  concerns `AttentionUseCases::inspection`, which should stay equal to `authorize(Inspect)`; the
  narrowing belongs to the workspace scope.
- **Instruction lesson:** observation — a decision recorded during a merge ("revisit in B2
  review") changed a gated invariant without a test. Candidate: when integrating another plan,
  re-run each gated invariant against the new entity states it introduces before recording a
  deferral. Scope: this workflow's main-integration step.
- **Resolution history:** 2026-11-28 open.
  2026-11-28 recheck `UI-DEP-WS2-B1-R4` (digest `e23ad85b…7b16`): **fixed**. `WorkspaceScope.inspectable` is `InspectionContext::inspectable()` narrowed in `scope()` to visible (active) departments; `operational`, `inspects`, the metrics and attention-count attribution, the work preview's channels and the slow log read it, and no other use of `scope.inspection` for desks remains. `InspectionContext` is unchanged. `department_workspace_metrics_leave_out_an_archived_unit` asserts card done 1 / attention 1 before archiving, then no card, summary == Σ cards with done and attention 0, and `NotFound` for the unit's attention page; the owner is the discriminating reader (the Ops lead never read that desk). Reviewer run: 17 passed.

## UI-DEP-WS2-B1-F8 — Optional: goal units and bind-order modelling

- **Context:** as `UI-DEP-WS2-B1-F7`.
- **Classification:** optional suggestion · low.
- **Evidence:** (a) a goal unit's card counts work on the desks it owns, like any department;
  runs recorded for the goal on other desks (`workflow_runs.goal_unit_id`) are counted under
  those desks' departments. That follows the "direct desks" decision, but a goal card can read
  zero while the goal has work; worth a label or a line in `docs/departments.md` in B2/B4.
  (b) `reads_tests.rs` `desk_parameters` models department then channels; `push_run_page` binds
  the goal between them, so a shape with both a goal and channels would be modelled in the wrong
  order. No such shape exists today.
- **Resolution history:** 2026-11-28 open (optional).
  2026-11-28 recheck `UI-DEP-WS2-B1-R4`: carried into B2 by the author (label or docs line for goal cards); the bind-order note left as is. Remains open, optional.

  2026-11-29 round `UI-DEP-WS2-B5-R1` (digest `d1c8e7b2…7db7`): (a) **fixed**: `docs/departments.md` now says a goal's card counts its own desks, a run for the goal elsewhere counts under that desk's department, and the goal's status counts every run for it. (b) unchanged; no shape combines goal and channels.
  2026-11-29 round `UI-DEP-WS2-B7-R1` (HEAD `3fab05bb`, digest `fd968c66…8c94`): (b) **fixed**. `desk_parameters` models the goal between the department and the channel list, as `push_run_page` binds them, and the bind-order test has a goal-only shape and a goal with department and desks. Finding closed.
---

Common context for the `UI-DEP-WS2-B2-F*` entries: 2026-11-28 · workflow
`implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) ("B2 implementation — map and directory")
· review [REVIEW.md](REVIEW.md) · batch B2 · stage batch review · round note `UI-DEP-WS2-B2-R1` in
[agent-review-notes.md](agent-review-notes.md) · reviewer claude-fable-5-2, effort requested medium
(not observable) · phase `ws2` · worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2` ·
HEAD `84746971` · digest `8385095d2789043e059311c97de811c07d1df593a4ca8ccd5ae936cdd160ff3d` · gate
`UI-DEP-WS2-D1` revision 2 · coordination revision 3. All are implementation or verification
defects of B2; none originates in the gated decision.

## UI-DEP-WS2-B2-F1 — A manager of a department with no desks sees zero on the card and "restricted" in the inspector

- **Classification:** actionable defect · low · correctness.
- **Evidence:** `build_card` gives metrics (zero) when the reader inspects a desk of the
  department or manages it and it owns none (accepted in B1). `DepartmentWorkspace::snapshot`
  still sets `attention` and `work` only when `scope.inspects(department)`
  (`src/application/department_workspace/mod.rs:443`), and `inspector::work` renders
  `restricted()` when either is `None`. So for a new department with no desks, its owner or lead
  sees the card and the inspector's own indicators at zero, and the Work tab saying "Team work is
  shown to the people who manage a department, on the desks they can open" with no View work
  link. Found by reading; the exported fixtures have no deskless department and no route test
  covers one for a manager.
- **Required:** the snapshot's operational slots follow the card's rule (empty lists, "No current
  work.") and a route test for a managed deskless department.
- **Resolution history:** 2026-11-28 open.
  2026-11-28 recheck `UI-DEP-WS2-B2-R2` (digest `d33f419a…6435`): **fixed**. `snapshot` fills attention and work whenever the card has metrics; for a deskless managed department the manager entry and the run list both read an empty desk list and return nothing. Asserted in `department_workspace_metrics_states_windows_ownership_and_summary` (reviewer run: passed).

## UI-DEP-WS2-B2-F2 — The summary caption follows the role, not whether the scope is narrowed

- **Classification:** actionable defect · low · requirements (challenge to decision B2-a).
- **Evidence:** plan 02: label the summary "Work on department desks" and, *when desk grants or
  management narrow it*, "Work on desks you can inspect". `summary`
  (`pages/department_workspace/mod.rs:273-277`) chooses by `administers_company()`. A root admin
  is not exempt from desk view grants (`Channel::viewer_access` exempts the owner only), so an
  admin who cannot read a members-only desk gets numbers that leave that desk out under the
  caption that claims all department desks. No test asserts either caption.
- **Required:** choose the caption from the scope (every desk of the visible departments is
  inspectable or not), with a test for an admin without a desk grant and for a lead.
- **Resolution history:** 2026-11-28 open.
  2026-11-28 recheck `UI-DEP-WS2-B2-R2` (digest `d33f419a…6435`): **fixed**. `WorkspaceListing.narrowed` (inspected desks fewer than the desks the visible departments own) chooses the caption; `department_workspace_captions_and_menus_follow_each_reader` covers owner, a root admin without grants (narrowed), the same admin once every desk is public (not narrowed) and a lead (narrowed).

## UI-DEP-WS2-B2-F3 — A poll that starts inside the search debounce drops the typed search

- **Classification:** actionable defect · low · correctness (polling rules of plan 02).
- **Evidence:** `workspace.js` `htmx:beforeRequest` runs `clearTimeout(dw.search)` for every
  request of the workspace, the 30-second poll included. A poll starting within the 250 ms
  debounce cancels the pending submit; its response is for the old URL and, being a poll, keeps
  the typed value. The field then shows the new text over unfiltered results until the reader
  types again or presses Enter. The browser test types with no poll in flight.
- **Required:** only a newer navigation may cancel the debounce (or re-arm it after a poll), with
  a browser test that fires the poll between a keystroke and the debounce.
- **Resolution history:** 2026-11-28 open.
  2026-11-28 recheck `UI-DEP-WS2-B2-R2` (digest `d33f419a…6435`): **fixed**. A pending debounce sets `searchPending`; a poll skips while it is set and only a navigation clears the debounce. `department_workspace_poll_inside_the_search_debounce_keeps_the_search` passed in the reviewer's browser run.

## UI-DEP-WS2-B2-F4 — Menu gating, refresh failure and revocation are implemented but not exercised

- **Classification:** actionable defect · low · verification.
- **Evidence:**
  1. Settings menu: tested for the owner (all five anchors) and a plain member (no button). The
     roles that distinguish the Administration table are not: a child lead (members, desks and
     caps of their own department, edit and roles only for departments below it), a root lead
     (no root members or roles, no Company settings) and a root admin. `settings()` composes the
     rules itself (`manages(id)` for desks and caps, owner-only Company settings), so the
     Departments-tab tests do not cover it. The planned mapping named `department_workspace_menu_*`.
  2. Plan 02's refresh rules — a failed refresh keeps the prior data with "Could not refresh" and
     Retry; a 401/403/404 removes protected content — are in `workspace.js` and no browser test
     triggers a non-2xx, a network failure or a revocation.
  3. `…late_poll_after_company_change…`: the company switch is a full page load, so the late
     response reaches a destroyed page. The script's own fences (generation, `data-company`
     against the requested company) are not what the assertion proves; the reversed-selection
     tests do prove the generation fence.
  4. A run link in the Work preview only for a company administrator (decision B2-b) has no
     assertion for a non-admin manager.
- **Required:** tests for 1, 2 and 4; for 3 either an in-page case (a held response for another
  company released after a newer read) or record it as not exercised with what the stand-in
  leaves unproved.
- **Resolution history:** 2026-11-28 open.
  2026-11-28 recheck `UI-DEP-WS2-B2-R2` (digest `d33f419a…6435`): **fixed**. Menus asserted for owner, root admin, child lead (root, own, sub) and root lead against the Administration table; browser tests for a 503 with Retry and the last-updated time, a 404 revocation, and an in-page response for another company; `run_row` unit-tested for the administrator-only link. All passed in the reviewer's runs.

## UI-DEP-WS2-B2-F5 — Optional: smaller observations

- **Classification:** optional suggestion · low.
- **Evidence:** (a) on a failed refresh the status line replaces "Updated <time>", so the time of
  the last successful reading is no longer shown although the plan asks for it. (b)
  `.dw-map-scroll` is a focusable `div` with `aria-label` and no role. (c) on the map, "More
  departments" replaces the page, so later pages show their cards as "Parent outside this view";
  explicit, but the tree is never whole above 100 nodes. (d) decision B2-d stands as recorded:
  Open, View work and View all point at `/ui/departments/{id}`, which answers 404 until B3; B2
  must not ship alone. (e) New department is offered only in the empty tree.
- **Resolution history:** 2026-11-28 open (optional).
  2026-11-28 recheck `UI-DEP-WS2-B2-R2` (digest `d33f419a…6435`): (a) and (b) adopted; (c), (e) left as is with reasons; (d) stays a sequencing constraint for B3. Closed.

---

Common context for the `UI-DEP-WS2-B3-F*` entries: 2026-11-28 · workflow
`implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) ("B3 implementation — department detail")
· review [REVIEW.md](REVIEW.md) · batch B3 · stage batch review · round note `UI-DEP-WS2-B3-R1` in
[agent-review-notes.md](agent-review-notes.md) · reviewer claude-fable-5-2, effort requested medium
(not observable) · phase `ws2` · worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2` ·
HEAD `84746971` · digest `43e932c6351aa0198fa21690c7b1aa0ac78722d41da0b8d1af163365884ecc80` · gate
`UI-DEP-WS2-D1` revision 2 · coordination revision 3. Implementation or verification defects of
B3; none originates in the gated decision.

## UI-DEP-WS2-B3-F1 — An index was added to `workflow_run_events` without the plan evidence the repository requires

- **Classification:** actionable defect · medium · performance / repository instructions.
- **Evidence:** the init schema gains `workflow_run_events_newest (company_id, created_at DESC,
  run_id DESC, sequence DESC)` for `channel_activity`. `src/adapters/persistence/AGENTS.md`
  ("Change performance only from production evidence"): collect representative `EXPLAIN
  (ANALYZE, BUFFERS)` and statistics first and record the before/after plan with the change;
  plan 01 §4: "Add an index only if the relevant EXPLAIN evidence warrants it". TASK.md and
  `logs/` hold no plan for this statement, and the realistic-volume plan is declared NOT
  EXERCISED until B4. The statement filters on `run.channel_id` through a join, so the new index
  can only supply the order: for a department with few events in a busy company it walks the
  company's events newest first until the limit is met, and the table takes an extra index write
  on every run event of every tenant. Whether that beats driving from the desks' runs
  (`workflow_runs` by channel, then their events) is not shown.
- **Required:** record `EXPLAIN (ANALYZE, BUFFERS)` of the production statement and binding with
  and without the index at a volume where the choice matters (many events in the company, few on
  the department's desks, and the reverse), keep the index only if it is what the plan uses and
  needs, and add the slow-read signal for the activity read (the snapshot's log does not cover
  `detail`).
- **Instruction lesson:** existing guidance was not applied; no new instruction.
- **Resolution history:** 2026-11-28 open.
  2026-11-28 recheck `UI-DEP-WS2-B3-R2` (digest `4b77fbdb…c974`): **fixed**. The index is gone from the init schema (the ws2 schema delta is again the three icon lines); `channel_activity` uses the existing indexes and `detail` logs slow reads. The realistic-volume plan and any index decision are a B4 gate item, still NOT EXERCISED.

## UI-DEP-WS2-B3-F2 — "Done" and the Succeeded list disagree, and the indicators lead nowhere

- **Classification:** actionable defect · low · requirements.
- **Evidence:** plan 01 §3 gives each indicator a destination: Running and Waiting → the Work tab
  with that filter, Need attention → the list with the same predicate, Done → "Work tab,
  Succeeded + same time window". `work_page`
  (`src/application/department_workspace/detail.rs:187-234`) passes no window, so Succeeded lists
  every succeeded run ever while the strip above it says "Done today N"; plan 03 requires the
  numbers on the page to agree. The four indicators render as plain `div`s
  (`pages/department_workspace/mod.rs`, `metrics`), on the detail page too, so none of the
  destinations exists as a link. No test compares the Succeeded page with the done count.
- **Required:** bound the Succeeded view by the scope's cutoff (or label it all-time and offer
  the windowed view), link the detail page's indicators to their filters, and assert the page
  length equals the count for a fixture straddling the cutoff.
- **Resolution history:** 2026-11-28 open.
  2026-11-28 recheck `UI-DEP-WS2-B3-R2` (digest `4b77fbdb…c974`): **fixed**. `RunFilter.finished_since` (`finished_at >= $n`) is set to the scope's cutoff for the Succeeded view only, the same predicate the done count uses; the two existing producers pass `None`. A department's indicators link to its Work tab filters; the company summary stays unlinked. `department_workspace_detail_succeeded_lists_what_done_counts` and `department_workspace_indicators_open_the_list_they_count` passed in the reviewer's run.

## UI-DEP-WS2-B3-F3 — Two new reads are not exercised on the path that matters

- **Classification:** actionable defect · low · verification.
- **Evidence:**
  1. `run_agents` is new SQL joining executions, `agent_history_exchanges` and `agents`. Every
     test asserts an empty result; the labels `AI · name` and "Multiple agents" are unit-tested
     on hand-built vectors. Whether an agent on an open step is found, a finished step's agent
     left out and another run's agent not attributed is unproved. The author declares the gap;
     the plan asks for the actual agent where available, and exchange fixtures exist
     (`agent_history_department_tests.rs`).
  2. Activity's authorization is the desk list passed to `channel_activity`. The DB test reads
     as the owner, who inspects every desk, and shows only that another department's events are
     absent. The case that distinguishes "inspectable" from "owned" — a manager of a department
     with one readable and one unreadable desk — is not tested for Activity or for the Work page.
  3. `/ui/channels?…&channel_id=` (Configure) is asserted as present, not as a destination that
     opens for a manager who cannot read the desk.
- **Required:** tests for 1 and 2; for 3 a route assertion or a recorded stand-in.
- **Resolution history:** 2026-11-28 open.
  2026-11-28 recheck `UI-DEP-WS2-B3-R2` (digest `4b77fbdb…c974`): **fixed**. `department_workspace_run_agents_name_the_agents_on_open_steps` (a run with an exchange on an open step is named, an idle run is absent, a completed step drops out); `department_workspace_detail_narrows_work_and_activity_to_readable_desks` (a manager with one readable and one unreadable desk sees only the readable desk's run and events, and lists both desks); `department_workspace_configure_opens_the_managed_desk_settings`. All passed in the reviewer's run; the third was taken by name and result.

## UI-DEP-WS2-B3-F4 — Optional: smaller observations

- **Classification:** optional suggestion · low.
- **Evidence:** (a) changing the completion period on the Work tab drops the chosen filter (the
  period form carries no `filter`). (b) `UI-DEP-WS2-B1-F6` stays open: by the author's reading a
  lead who inspects the desk could open a decision read-only, unproved, escalations untraced;
  links stay off and the question is with the user. (c) Activity names the acting account by
  username; run pages already do, so no new disclosure was found, but it was not compared field
  by field. (d) `desk_names` reads every owned desk of the department on each Work or Activity
  page. (e) The detail page offers no in-page member forms; the plan allows routing to the
  existing ones.
- **Resolution history:** 2026-11-28 open (optional).
  2026-11-28 recheck `UI-DEP-WS2-B3-R2` (digest `4b77fbdb…c974`): (a) was already correct by `context_fields` and is now asserted; the reviewer's observation was wrong and is withdrawn. (b)–(e) unchanged. Closed; `UI-DEP-WS2-B1-F6` remains with the user.

---

Common context for the `UI-DEP-WS2-B4-F*` entries: 2026-11-28 · workflow
`implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) ("B4 implementation — integration and
verification", "B4 checks") · review [REVIEW.md](REVIEW.md) · batch B4 (AC9) · stage batch review
· round note `UI-DEP-WS2-B4-R1` in [agent-review-notes.md](agent-review-notes.md) · reviewer
claude-fable-5-2, effort requested medium (not observable) · phase `ws2` · worktree
`/Users/mac02/orca/workspaces/openbot/ui-departments-2` · HEAD `84746971` · digest
`fa477a6046453cca72c1e787af73d60025b3926b5cece8323fc8999db45024de` · gate `UI-DEP-WS2-D1`
revision 2 · coordination revision 3.

## UI-DEP-WS2-B4-F1 — No test or capture renders a page with live work: attention rows, work rows, a lead or members

- **Classification:** actionable defect · medium · verification (acceptance evidence of plans 03
  and 04).
- **Evidence:** the author lists as a known gap that the four-department reference fixture with
  live counts is not built because the HTTP fixture seeds no runs. The consequence is wider than
  the screenshots. Every page rendered through the handler — in the route tests, the browser
  suite and the 24 captures — has no run, no attention item, no lead and no member in the
  selected department (`logs/b4-screenshots/detail-1600x1000-light.png`: all four indicators 0,
  "Nothing needs attention.", "No work in progress.", "No lead assigned", "0 AI agents · 0
  people"; the map capture likewise). The renderers for those rows
  (`pages/department_workspace/detail.rs` `attention_list`, `work_row`, the activity rows;
  `inspector.rs` `attention_row`) are reached only by two unit tests on hand-built values
  (`run_row`, `owner`); `grep` of the route and pages tests finds no assertion on a rendered
  attention row, Review link, work row or activity row. The DB-backed tests that do create runs
  and attention items stop at the application values. So these are unproved at the level the
  plan asks for: plan 03 focused proof "real action destinations; null attention href", "People
  and AI leads … avatar fallback" on the page; plan 03 "For the Support fixture it reads 18
  Running, 4 Waiting, 3 Need attention, 42 Done today"; plan 04 evidence rows Map ("human/AI lead
  avatars"), Detail ("attention and work previews … valid review … destinations") and "Use
  fixtures matching the reference's four departments for visual comparison"; README "recognizable
  with real data". Layout, shell and empty states are shown and are recognizably the reference's.
- **Required:** one fixture through the real handler with a lead (person and agent), members,
  open runs and attention items on a department's desk, with (1) route assertions on the rendered
  rows — an administrator's Review and run links, a non-admin manager's items with next-action
  text and no link, owner label, desk, state, an activity row, avatar or initials; (2) the
  desktop captures retaken from it for map, directory and detail. Reference counts need not be
  18/4/3/42; non-zero and consistent across card, row, inspector and detail is the point.
- **Instruction lesson:** observation — a fixture limitation was recorded as a missing
  screenshot rather than traced to the assertions it removes. No new instruction; the
  verification-contract reference already asks what a stand-in leaves unproved.
- **Resolution history:** 2026-11-28 open.
  2026-11-28 recheck `UI-DEP-WS2-B4-R2` (digest `503fda21…7486`): **fixed**. A live fixture (person and agent leads, members, open, failed and succeeded runs) is served through the real handlers; `department_workspace_live_pages_show_work_attention_leads_and_members` asserts the rendered map card, inspector, Ops overview as administrator (Review and run links, owner, desk, state) and as the non-admin lead (same two items, no link, no run link), Activity rows and the Support roster, with counts agreeing across card, inspector, page and summary. A browser test checks the same pages and writes 12 live captures; the reviewer looked at the detail and map captures at 1600×1000 (light). Reviewer runs: 42 passed, 2 ignored; browser 14 of 14.

## UI-DEP-WS2-B4-F2 — Optional: what the final report must not overstate

- **Classification:** optional suggestion · low · verification reporting.
- **Evidence and reviewer's judgement of the stated gaps:**
  1. Failure dispositions are supported by the retained logs and the tree. Clippy: nine
     `redundant_field_names` errors in eight files that `git diff HEAD` shows identical to main,
     lint configuration unchanged; the reviewer's own run with that one lint allowed exits 0 on
     the final tree (`logs/b4-r1-reviewer-clippy.txt`). `doop_agent_current_preparation…`:
     asserts 7 against main's 9 in a test file identical to main. Cloudroom (8): the log shows
     `ERR_MODULE_NOT_FOUND: zod`; they pass in the rerun after `npm ci`. Doop document tests:
     time out in parallel, six of six pass serially at load 10. None touches code this branch
     changes. These remain failures of the gate, not passes.
  2. The database-backed suite and the stack budget ran before the two last edits (labels, one
     assertion, an ignore string); the targeted reruns cover them. Acceptable, and it should be
     said as such.
  3. Gates skipped at the user's request are unverified locally; AC9's "full gate green" is
     therefore not met and must be reported as narrowed by the user, with `scripts/check.sh` as
     the remaining command. Not a defect of the batch.
  4. Query count: by reading, the reviewer agrees there is no per-department statement (scope,
     chunked summaries, one run count, one attention count; per tab a fixed set). Inspection,
     not measurement; plan 04's Scale row asked for query-count evidence.
  5. `trail check` exits 1 on keyword overlaps; the matches shown are advisory or unrelated.
  6. Plan figures at volume: Work "succeeded in 30 days" 147–276 ms and the generic "succeeded
     today" 398–470 ms are recorded with a revisit signal; under the 500 ms line but close.
- **Resolution history:** 2026-11-28 open (optional).
  2026-11-28 recheck `UI-DEP-WS2-B4-R2` (digest `503fda21…7486`): recorded by the author, including that AC9's full gate is not met because the user narrowed it and that `scripts/check.sh` remains to be run. Closed.

## UI-DEP-WS2-B4-F3 — Optional: R1's evidence files were overwritten by the R2 reruns

- **Context:** 2026-11-28 · round `UI-DEP-WS2-B4-R2` (correction recheck) · digest
  `503fda2155becd89e331e964f6aef7d73a1f71031496c6fd0b4beab7ebd17486` · otherwise as the B4 entries.
- **Classification:** optional suggestion · low · evidence retention.
- **Evidence:** the author records that the R2 reruns overwrote `logs/b4-workspace.txt`,
  `logs/b4-departments-browser.txt` and `logs/b4-screenshots/`, so
  `UI-DEP-WS2-B4-R1.evidence.json` no longer matches its files. The verification-contract
  reference keeps evidence files immutable once a manifest relies on them and gives a changed
  check a new round's files. R1 ended in changes required, so no acceptance rested on it, and the
  R2 manifest hashes the current files. Same pattern as the overwritten log noted under
  `UI-DEP-WS2-B1-F6`.
- **Suggested:** name logs and capture folders per round.
- **Resolution history:** 2026-11-28 open (optional).

  2026-11-29 round `UI-DEP-WS2-B5-R1` (digest `d1c8e7b2…7db7`): **adopted**: B5 logs are named `b5-r1-*`, with the first failing run and the forced-off run kept in their own files.
  2026-11-30 round `UI-DEP-WS2-B8-R1`: the stale R1 manifest turned the repository's retained-evidence gate red on main. B8 re-declares its two overwritten checks NOT EXERCISED with the reason and a pointer to R2. See `UI-DEP-WS2-B8-F1`.
---

## UI-DEP-WS2-B8-F1 — Optional: a historical round's manifest was amended, and the gate is not yet green

- **Context:** 2026-11-30 · workflow `implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) ("B8 —
  the full suite and what it reported") · review [REVIEW.md](REVIEW.md) · batch B8 · stage batch
  review · round note `UI-DEP-WS2-B8-R1` in [agent-review-notes.md](agent-review-notes.md) ·
  reviewer claude-fable-5-2, effort requested medium (not observable) · phase `ws2` · worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2` · HEAD `d2152d1b` · digest
  `fd39f7c404fc0a57024dde08b631866c21ccd479bfb95d7b92489425b2bc195f` · coordination revision 3.
- **Classification:** optional suggestion · low · evidence retention / reporting.
- **Evidence:**
  1. `logs/UI-DEP-WS2-B4-R1.evidence.json` is edited: two checks that were PASS are now NOT
     EXERCISED because their files were overwritten in R2. The verification-contract reference
     says not to rewrite historical rounds; here the alternative was a permanently failing
     repository gate, the reason is written into each entry, R1 was a changes-required round and
     B4's acceptance rests on R2. Accepted as the honest repair; the original is in git history
     (`b1540d4b`).
  2. `scripts/check.sh` has not been run in full since the last two fixes (the knowledge browser
     test and the attribution log capture). Each has focused evidence, the author's stress runs
     and the reviewer's own runs, but the two gates they belong to have not been seen PASS inside
     the gate. Three further gates are red for Doop reasons the user deferred. TASK.md and
     HANDOFF.md say so ("not fully green until the Doop stage closes; run it again after that").
- **Suggested:** when the Doop stage closes, one full `scripts/check.sh` whose summary is kept as
  the AC9 evidence.
- **Resolution history:** 2026-11-30 open (optional).

---

Common context for the `UI-DEP-WS2-B10-D1-F*` entries: 2026-11-30 · workflow
`implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) ("B10 — workflow workers chain a run's
steps without waiting a poll") · review [REVIEW.md](REVIEW.md) · batch B10 · stage architecture
gate · round note `UI-DEP-WS2-B10-D1-R1` in [agent-review-notes.md](agent-review-notes.md) ·
reviewer claude-fable-5-2, effort requested medium (not observable) · phase `ws2` · worktree
`/Users/mac02/orca/workspaces/openbot/ui-departments-2` · HEAD `6781cde2` · decision
`UI-DEP-WS2-B10-D1` revision 1 (nothing implemented). All originate in the gated decision.

## UI-DEP-WS2-B10-D1-F1 — Two early rescans reach the successor only when one company has work and the pass was at its end

- **Classification:** actionable defect · medium · architecture / correctness of the stated
  outcome.
- **Evidence:** `discover` (`src/adapters/persistence/workflow/fair_polling.rs:55-83`) serves one
  company per scan, the next after `after_company` among companies with any eligible job
  (`company_query`, not horizon-bounded), and wraps a company's horizon only on a scan of *that
  company* that returns no row. So after a step of company X commits:
  - with K companies holding eligible work, X is scanned again only after the other K−1; its
    wrap scan and the scan that sees the successor are 2K scans away. The two granted rescans go
    to other companies, and if their candidates are `Settled` nothing further is granted;
  - even alone, if the page that advanced was not the last of X's pass (more jobs past
    `after_job`, including waits that are candidates but not yet resumable), further non-empty
    scans come before the wrap.
  Decision item 2 says "the second covers the horizon wrap" and the user was told real runs get
  about a second faster per step. That holds for a single busy tenant at the end of its pass,
  which is the test fixture, not production in general. Nothing breaks in the other cases; the
  benefit silently disappears.
- **Required:** either state the bound and when it applies, and choose the grant accordingly, or
  pick a mechanism that does not depend on the scan order (see F3). The verification plan needs
  a two-company case that shows what the design actually delivers.
- **Resolution history:** 2026-11-30 open.
  2026-11-30 recheck `UI-DEP-WS2-B10-D1-R2` (decision revision 2): **resolved by the change of approach**: the worker continues on the successor persistence names, so nothing depends on scan order, company count or the horizon.

## UI-DEP-WS2-B10-D1-F2 — `Advanced` is defined by "something committed", not by "a next step is ready"

- **Classification:** actionable defect · medium · architecture (hot-loop rule, and the goal).
- **Evidence:** the user's choice is "when a step completes and the run's next step is ready".
  The ports already say that exactly: `CommittedWorkflowStep.successor: Option<ActivationRequest>`
  (`completion.rs:15-22`, returned by `complete_io` and inside `WaitProgress::Completed`) and
  `BatchResult.continuation` (`batch.rs:55-62`). Decision item 1 instead lists committed
  transitions, which is both too wide and too narrow:
  - too wide: `expire_run → true`, `WaitProgress::Expired` and `Failed`, a committed guard
    failure and a completion without a successor end work; they create nothing to rescan for.
    `src/application/AGENTS.md` allows a zero-delay decision only when rows left the claimable
    set *and* is explicit that failed rows are not evidence of backlog; item 1's "an I/O
    completion that committed" does not say whether a durable failure retirement
    (`complete_io → None`) or a retryable failure that leaves the same job claimable counts, and
    if either does, a failing step is re-scanned at the 50 ms floor until its attempts run out;
  - too narrow: `WaitProgress::Continued` ("its parked agent job was reopened") and `NextRound`
    ("the next round's child and wait now exist") are not listed, so they are `Settled`.
    `Continued` is the agent tool-call path, the one TASK.md's own B8 timing names as the Doop
    tests' extra cost ("each wait resumption costs another ~3 s").
  `retire_expired_io`, `retire_exhausted_work` (both `bool`), `consume_message_receipts` (`u16`),
  `resume_finalization` and the suspended and released outcomes of `supervise_io` are not mapped
  at all.
- **Required:** define `Advanced` as "this call left a job that is claimable now" and give the
  full table, one row per `Done` path of `process_once`, `execute_io`, `complete_confirmed` and
  `fail_on_guard`, with the field that decides it; say explicitly that a failed or retried
  attempt is `Settled`.
- **Resolution history:** 2026-11-30 open.
  2026-11-30 recheck `UI-DEP-WS2-B10-D1-R2` (decision revision 2): **resolved for I/O steps and waits**: continuation needs `Committed` and a named successor; `Continued` continues on the same job, which the reviewer confirmed (all three producers call `reopen_job(db, scope)` on the candidate's own job, due now); failures, refusals, replays, expiry, retirement and `NextRound` do not continue. The pure-batch source is not yet conditioned the same way: see `UI-DEP-WS2-B10-D1-F6`.
  2026-11-30 recheck `UI-DEP-WS2-B10-D1-R3` (decision revision 3): the pure source is now conditioned (`UI-DEP-WS2-B10-D1-F6`). Fully resolved.

## UI-DEP-WS2-B10-D1-F3 — Simpler alternatives are not weighed, and one of them is where the delay comes from

- **Classification:** actionable defect · low to medium · architecture (the gate asks for the
  decision and its alternatives).
- **Evidence:** the two-scan delay is a property of the horizon, not of the worker's pacing: a
  job created after a company's last empty scan is invisible to the next scan of that company
  and only wraps it. That applies equally to the existing `worker_wakeups` hint for a newly
  admitted run, which by this reading buys a wrap scan and then waits a full interval. D1 keeps
  the horizon and adds scans around it. Not discussed:
  1. the worker already holds the successor's identity (`successor`, `continuation`); it could
     process it directly, with a small per-page bound, without any rescan — or hand it to the
     existing sticky path (`workflow_dispatch_demand`, which `poll_fair` serves before
     discovery);
  2. `discover` could wrap and query once more in the same transaction when a company's pass
     comes back empty, which halves the delay for successors and admissions alike and makes one
     hint enough;
  3. notifying `worker_wakeups` from the completion path, which alone yields the wrap scan only.
  Each has a fairness cost (1 lets one run hold a slot for its bound; 2 changes when new arrivals
  join a pass) that the decision should state and choose between.
- **Required:** record the alternatives with their fairness and hot-loop risks and why the chosen
  one is preferred; if the horizon stays, say why.
- **Resolution history:** 2026-11-30 open.
  2026-11-30 recheck `UI-DEP-WS2-B10-D1-R2` (decision revision 2): **resolved**: early rescans, a completion wakeup, a re-query inside `discover` and sticky demand are each weighed with a reason.

## UI-DEP-WS2-B10-D1-F4 — The planned tests would not show the change or its limits

- **Classification:** actionable defect · low · verification.
- **Evidence:**
  1. "A multi-step pure run … finishes in well under one poll per step": `process_once` already
     advances pure steps sixteen at a time (`advance_pure` with `BatchBudget::new(16, 100 ms)`),
     so a pure run may meet that today. The discriminating runs are an I/O step followed by
     another step and a wait resumption that reopens a job, each failing before the change.
  2. The poison test covers `Settled` pages only. The rule in `src/application/AGENTS.md` is
     about failures: a page of candidates whose handler fails, run twice without advancing time,
     must not be rescanned early (ties to F2).
  3. No case with two companies (F1), none for a page that advances and is not the end of the
     pass, none for the cost side: scans per second per worker for a long-running loop, which
     rises from one to up to twenty and should be bounded or at least measured and logged.
  4. "Competing-claimant tests unchanged and passing" is not a competing-claimant test of the
     new behaviour: two workers that both hold early rescans for the same successor.
- **Required:** add these to the verification plan.
- **Resolution history:** 2026-11-30 open.
  2026-11-30 recheck `UI-DEP-WS2-B10-D1-R2` (decision revision 2): **resolved in the plan**: I/O→I/O and a `Continued` agent job as the discriminating runs, a failing-handler poison page, two worker groups with handler call counts, a second company progressing while the first chains. Cases for `UI-DEP-WS2-B10-D1-F5` and `-F6` are still to be added.
  2026-11-30 recheck `UI-DEP-WS2-B10-D1-R3` (decision revision 3): the cases for F5 and F6 are in the plan. Resolved; the tests remain NOT EXERCISED until the batch.

## UI-DEP-WS2-B10-D1-F5 — What a continuation's result does to the page, and the bound per page, are not stated

- **Context:** 2026-11-30 · round `UI-DEP-WS2-B10-D1-R2` · decision `UI-DEP-WS2-B10-D1` revision 2 ·
  otherwise as the B10 entries. Originates in the gated decision.
- **Classification:** actionable defect · low to medium · architecture (fairness, demand protocol).
- **Evidence:**
  1. `WorkflowWorker::run` (`worker.rs:96-115`) reacts to each candidate's result: `Unsupported`
     with a sticky page withdraws `page.demand`; `Deferred` breaks out of the page ("Outstanding
     supported demand must get the very next retry"). A continuation goes through the same
     `process()` and can return either: `claim_io` returns `None` → `Deferred` whenever the
     successor is already held by another worker, is not yet due (`lease_claim.rs:60-66`) or is
     refused capacity; an unsupported kind returns `Unsupported`. Revision 2 says the loop sits
     "in `run` around the existing `process`" but not whether a continuation's `Deferred` drops
     the rest of the polled page, or whether its `Unsupported` withdraws a demand ticket that
     belongs to the polled candidate. The first would delay the page's other candidates to the
     next poll whenever a chain meets a busy successor; the second would withdraw the wrong
     ticket.
  2. The bound is per chain: 16 continuations or one poll interval. A page holds up to
     `page_size` candidates, all of one company, each of which may start a chain, so one worker
     can spend `page_size` × one interval of chain time, plus its steps' own durations, before it
     scans another company. Item 3's "at most about one poll interval longer than today's single
     candidate" is per candidate, not per scan.
- **Required:** state that any continuation result other than a further named successor ends the
  chain and nothing else (no page break, no demand withdrawal, error logged as for a candidate),
  and bound chain time per page (one budget shared by the page's chains) or state and justify
  the per-page worst case. Add both to the unit tests: a `Deferred` continuation followed by a
  remaining page candidate that is still processed in the same pass; a sticky page whose
  continuation is `Unsupported` leaves the ticket alone; a full page of chaining candidates stays
  inside the stated bound.
- **Resolution history:** 2026-11-30 open.
  2026-11-30 recheck `UI-DEP-WS2-B10-D1-R3` (decision revision 3): **fixed in the decision text**. Point 3: page reactions apply to the polled candidate's result only; any continuation result other than a further named successor ends the chain and nothing else. Point 4: one budget per polled page (at most `page_size` continuations and one poll interval of continuation time, checked before each). Both have unit tests in the plan.

## UI-DEP-WS2-B10-D1-F6 — The pure-batch continuation is not tied to a committed step

- **Context:** as `UI-DEP-WS2-B10-D1-F5`.
- **Classification:** actionable defect · low · architecture (consistency with the stated
  invariant).
- **Evidence:** the invariant says a continuation needs a committed step and a named successor,
  and for I/O steps and waits item 2 excludes `Replayed`. For pure steps it takes
  `BatchResult.continuation` unconditionally. `batch.rs` sets it for `Boundary` (the job the
  batch stopped at, `:258-264`), for a yielded batch (`:358`) and for a **replay** of an already
  completed execution (`:403-430`), where nothing was committed by this call. A page of replayed
  candidates would then each walk up to sixteen already-finished executions, read-only and
  bounded, but against the rule the decision cites. Also unstated: that both `resume_wait` call
  sites count (the `Wait` candidate and the park-then-resume inside the `Job` branch), and what
  `completed == 0` with a continuation means.
- **Required:** condition the pure continuation on the batch's disposition and `completed`
  (not `Replay`, at least one step committed, or say why a replay may continue), name both wait
  sites, and add the replay case to the "no continuation" tests.
- **Resolution history:** 2026-11-30 open.

  2026-11-30 recheck `UI-DEP-WS2-B10-D1-R3` (decision revision 3): **fixed in the decision text**. The pure continuation requires `completed > 0`; checked against `batch.rs`: the replay result has `completed: 0`, a yielded batch and a boundary after progress carry the next job, failed and deferred results carry none. Both `resume_wait` sites are named; the replay and boundary-at-zero cases are in the no-continuation tests.
## UI-DEP-WS2-B10-D1-F7 — Optional: the texts of decision revisions 1 and 2 are no longer in TASK.md

- **Context:** 2026-11-30 · round `UI-DEP-WS2-B10-D1-R3` · decision `UI-DEP-WS2-B10-D1` revision 3 ·
  otherwise as the B10 entries.
- **Classification:** optional suggestion · low · records.
- **Evidence:** TASK.md now holds a four-line summary under "Decision D1, revision 1 — changes
  required" and the full text of revision 3; revision 2's text was edited into revision 3 and
  revision 1's was replaced by the summary. TASK.md's B10 section is uncommitted, so git does
  not hold them either. The review-notes reference asks that a gated decision's original text be
  kept before it is revised. What each revision said survives only as described in the
  reviewer's notes and findings for R1 and R2.
- **Suggested:** restore both texts under their own headings if they can be recovered; otherwise
  say in TASK.md that they were not kept.
- **Resolution history:** 2026-11-30 open (optional).

  2026-11-30 round `UI-DEP-WS2-B10-R1`: **fixed**. Revisions 1 and 2 are kept as `logs/b10-d1-r1.md` and `logs/b10-d1-r2.md` (presence checked, content not compared).
---

## UI-DEP-WS2-B10-F1 — Most of the tests the gate accepted are not in the batch, and the record does not say so

- **Context:** 2026-11-30 · workflow `implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) ("B10 —
  …", "Verification plan (F4)", "Implementation (r1)", "Checks (B10 r1)") · review
  [REVIEW.md](REVIEW.md) · batch B10 · stage batch review · round note `UI-DEP-WS2-B10-R1` in
  [agent-review-notes.md](agent-review-notes.md) · reviewer claude-fable-5-2, effort requested
  medium (not observable) · phase `ws2` · worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2` · HEAD `6781cde2` · digest
  `b138fbcb11622a089c276edf2e1e48bc2aef965165d9e74fa6a0998b4df82f99` · gate `UI-DEP-WS2-B10-D1`
  revision 3. Originates in the implementation's verification, not in the gated decision.
- **Classification:** actionable defect · medium · verification.
- **Evidence:** the batch has four unit tests of the three successor helpers and `ChainBudget`,
  and five database tests (three I/O steps in one pass; a one-candidate page stops after one
  successor; two workers run each step once; a failed step names no successor; a resumed wait
  continues on its pure successor). Decision revision 3's plan, which the gate pass accepted,
  also lists these, none of which exists and none of which TASK.md or the manifest records as
  dropped or NOT EXERCISED:
  1. a successor that returns `Deferred` ends the chain and **the rest of the page is still
     processed**; a successor that returns `Unsupported` **does not withdraw the page's demand
     ticket** — the two tests required by `UI-DEP-WS2-B10-D1-F5`. The code does this
     (`Ok(_) => {}` in the successor loop), by reading only;
  2. the **poison batch**: a full page of failing handlers, two iterations without advancing
     time, no continuation and no extra processing — the regression test
     `src/application/AGENTS.md` requires for a retryable worker queue. The one failed-step test
     is a single run, once;
  3. the time budget ending chaining inside `run` (only `ChainBudget` is unit-tested), and
     shutdown in the middle of a chain;
  4. a second company's run progressing while the first chains;
  5. a reopened agent job (`Continued`) continuing without a poll, asserted. The Doop document
     timings (157 s against 264–281 s; 30 s against 60–70 s) are consistent with it but assert
     nothing about which path ran;
  6. a replayed completion and an error not continuing, at the worker level (the helpers are
     unit-tested).
  The scripted-port, paused-time worker tests the plan describes were replaced by helper unit
  tests and database tests without a note.
- **Required:** add 1 and 2 at least as worker-level tests with a scripted port; add 3–5 or
  record each as NOT EXERCISED with its stand-in and what that leaves unproved; update the
  acceptance mapping and the manifest.
- **Instruction lesson:** observation, third occurrence in this phase (`UI-DEP-WS2-B1-F3`,
  `UI-DEP-WS2-B2-F4`): tests named in a passed gate's plan were not carried into the batch and
  the mapping did not show it. Candidate (scope: this workflow, TASK.md): at freeze, list each
  planned check of the gate with its test name or an explicit NOT EXERCISED.
- **Resolution history:** 2026-11-30 open.
  2026-11-30 recheck `UI-DEP-WS2-B10-R2` (digest `795716d2…b76c`): **fixed**. `worker_chain_tests.rs` drives `WorkflowWorker::run` against a scripted port under paused time, one test per missing item: a `Deferred` successor with the rest of the page run in the same poll; an `Unsupported` successor leaving the page's ticket while a polled `Unsupported` withdraws its own; a failing page twice with one run per candidate per page and a full interval between polls; the time budget stopping after three 400 ms successors; shutdown during a successor; a second company's job after the first run's sixteen successors in one poll; a `Continued` wait running the reopened job in the same poll; a pure replay and an error not continuing. Each assertion fails under the wrong behaviour by construction; the author's forced run without a budget fails the three budget-dependent tests. Reviewer run: 17 passed. Limits stated by the author and accepted: the scripted port refuses every I/O claim, so the poison page is made of erroring pure steps, and a failing handler's no-successor is covered by the single database test and the helper's unit test.

## UI-DEP-WS2-B10-F2 — Optional: smaller observations on the chain

- **Context:** as `UI-DEP-WS2-B10-F1`.
- **Classification:** optional suggestion · low.
- **Evidence:** (a) a run whose deadline passes mid-chain: the pure batch's deadline check
  returns a conflict and `claim_io` refuses a run past its deadline, so the successor is not
  executed; the worker logs "Workflow successor failed" at `warn` for what is an expected expiry,
  and the next poll expires the run as before. Read in `batch_commit.rs` and `lease_claim.rs`,
  not tested. (b) `ChainBudget` charges a successor's whole elapsed time, so one model call ends
  chaining for the rest of that page, as decided; nothing logs how often a budget ends a chain,
  so there is no signal for tuning it. (c) Whether a committed completion can name a successor
  with a future due time was not established; if it can, `claim_io` returns `None` and the
  chain ends, which the code handles.
- **Resolution history:** 2026-11-30 open (optional).

  2026-11-30 recheck `UI-DEP-WS2-B10-R2` (digest `795716d2…b76c`): (b) adopted: a `debug` line marks each chain a budget ends. (a) declined with a reason the reviewer accepts: a successor's error is logged at the level a polled candidate's is, and that path is unchanged. (c) unchanged. Closed.
## UI-DEP-WS2-B10-F3 — Unresolved: a local-agent end-to-end test timed out once with the worker change in its path

- **Context:** 2026-11-30 · workflow `implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) ("Final
  full gate (B8-F1) and what it found") · review [REVIEW.md](REVIEW.md) · batch B10 · stage
  recheck after the final gate · round note `UI-DEP-WS2-B10-R3` in
  [agent-review-notes.md](agent-review-notes.md) · reviewer claude-fable-5-2, effort requested
  medium (not observable) · phase `ws2` · worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2` · HEAD `6781cde2` · digest
  `f98a36563ca33dd1c1ccb3b92dd12922dd0c0749e39d1d6dcd89e960f88ff788`.
- **Classification:** verification gap, not an established defect · low to medium · correctness
  (concurrency) / verification. Acceptance-relevant until the rerun named below is in.
- **Evidence:** in `logs/b10-full-check.txt`,
  `cloudroom_e2e_cut_points_reconstruct_server_plugin_and_workers_without_blind_native_retry`
  passed in the database suite and failed in the stack-budget run, timing out in `ready()` (15 s
  for a local-agent call outcome). Its two workers run `WorkflowWorker::run` with a 50 ms poll
  and a page of two (`local_agent_e2e_tests.rs`, `Workers::start`), so the successor loop is on
  its path, with a budget of two successors and 50 ms per page. The author reports it passing in
  all four B8 suite runs (before the change), alone five of five and with its module three of
  three (after). By reading, the reviewer finds no way for chaining to hold a worker longer than
  the same steps held it when polled: a successor runs through the same `process_step`, the
  budget is checked before each one, the other worker keeps polling, and a refused claim ends
  the chain. That is an argument from reading, and one failure in two full runs after the change
  against none in four before is not enough to call it unrelated.
- **Required to close:** the rerun of both suite gates on the final tree
  (`logs/b10-r3-suites.txt`, unfinished at review time) with this test passing in the
  stack-budget run. If it fails there again, compare it at a 2 MiB stack under load with the
  chain disabled (`ChainBudget::admits` forced false) before anything else.
- **Resolution history:** 2026-11-30 open.

  2026-11-30 round `UI-DEP-WS2-B10-R3` continued (digest `f98a3656…f788`, recomputed): **closed as not caused by B10, on the evidence available; the gates themselves remain not passed.** Basis: (1) the alternating A/B on the Doop agent module at a 2 MiB stack fails with chaining on (5, 5, 4 of 7) and off (5, 6, 7 of 7) under load 12–27; (2) the traced failing run shows the `edit` job *polled*, not chained, held 13.4 s and then dropped, which matches the supervision arithmetic the reviewer checked in `lease.rs` and `supervise.rs` (heartbeat = 30 s / 3 = 10 s, guard = 2 s + 0.5 s; a renewal that misses it stops the step with `Persistence`), code B10 does not touch; (3) the agent-history crash child calls `process` once and has no successor loop. Limits: the first A/B (on 4 and 5 failures, off 0 and 2) pointed the other way and is explained as noise, not refuted by a quiet run; one chaining-off run failed 7 of 7 with no interrupted-edit lines, so 'the same signature both ways' is slightly overstated; the cloudroom timeout that opened this finding was not itself diagnosed, it passed in the rerun; the stack-budget gate has one completed run with the worker change, which failed on that timeout with no stack overflow reported, and one rerun that was stopped. Owed before anyone says the suite is green: the database suite and `scripts/stack-budget.sh` on a quiet machine.
---

Common context for the `UI-DEP-WS2-B11-F*` entries: 2026-12-01 · workflow
`implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) ("B11: a step survives a renewal that fails
while its lease still holds") · review [REVIEW.md](REVIEW.md) · batch B11 · stage architecture gate
`UI-DEP-WS2-B11-G1` · round note `UI-DEP-WS2-B11-G1-R1` in
[agent-review-notes.md](agent-review-notes.md) · reviewer claude-fable-5-2, effort requested medium
(not observable) · phase `ws2` · worktree `/Users/mac02/orca/workspaces/openbot/ui-departments-2` ·
HEAD `51b379f3` · decision `UI-DEP-WS2-B11-D1` revision 1 (nothing implemented). All originate in
the gated decision.

## UI-DEP-WS2-B11-F1 — The invariants cover expiry only; a renewal is also how a worker learns its job was taken away

- **Classification:** actionable defect · medium · architecture (concurrency).
- **Evidence:** the decision's invariant is "ownership is never assumed past an expiry the
  database confirmed", and that part holds: `live_window` anchors `expires` at the instant before
  the request, `renew_owned` only moves `lock_expires_at` forward to
  `LEAST(now + duration, run.deadline)`, so after an `Err`, a guard timeout or an unresolved
  ambiguous renewal the database expiry is at or after the local one, and other claimants judge
  both expiry and capacity by the database value. But expiry is not the only way a lease ends.
  `renew_io` returns `Ok(None)` when `lock_fence` fails or `live_window` finds the run no longer
  live (`native_mcp_run_live`) or the fenced row gone — that is, when the run was cancelled or
  expired, or the job was retired, completed or reopened by another path (leases are cleared in
  `maintenance.rs`, `recovery.rs`, `completion_job.rs`, `decision_approvals.rs` and others). The
  only cancel signal `supervise_io` has besides that is process shutdown. Today an unconfirmable
  renewal stops the handler at once; under D1 a handler whose run was cancelled keeps running,
  with the database unreachable, for up to the rest of the window (about 17 s of a 30 s lease, up
  to about 40 s at the 60 s maximum) before it stops. The decision's failure modes do not mention
  this case, nor say why it is acceptable (effects are marker-first and fenced, the completion
  rechecks the fence) or what its bound is.
- **Required:** state the case, its bound and the argument that nothing a revoked handler does in
  that interval can take effect; add a unit test for a failure followed by a refusal (`Err`, then
  `Ok(None)` → `LeaseLost` at the retry) and say whether the retry after a failure should come
  sooner than a full heartbeat for this reason.
- **Resolution history:** 2026-12-01 open.
  2026-12-01 recheck `UI-DEP-WS2-B11-G1-R2` (decision revision 2): **resolved in the decision text**. The revocation case is stated with its bound (`lease − heartbeat`) and the argument; the reviewer confirmed that effect preparation takes `lease::lock_fence` in `action_dispatch.rs`, `action_receipts.rs`, `workflow_tool_calls.rs:155`, `memory_steps.rs`, `jev_runtime.rs`, `jev_assets.rs`, `jev_authorization.rs`, `channel_call_target.rs`, `budget.rs` and `history_reader.rs` (call sites listed, bodies not read; message publishing not checked). The retry now comes after `retry_delay` (2 s), so a revocation is seen about 2 s after the database answers. Unit test (e) and database test (h) are planned.

## UI-DEP-WS2-B11-F2 — Every error is tolerated alike

- **Classification:** actionable defect · low to medium · architecture.
- **Evidence:** item 1 tolerates any `Err` from `renew_io`. The adapter distinguishes them:
  `Attempt::Failed` carries a database timeout (settled as not applied) or any other error
  (settled as refused), and an unresolved ambiguous attempt is a third case
  (`persistence_bound.rs`). A timeout or an unresolved outcome is the transient case the user
  asked about. A deterministic error — a guard violation, a constraint, a decoding failure — will
  fail the same way at each retry, so the step runs on for the rest of its window and is then
  released as a storage failure, with two more attempts on the global capacity row. The decision
  does not say whether that is intended.
- **Required:** either tolerate only the transient outcomes and stop at once on the rest, as
  today, or state why all errors are treated alike; a unit test for whichever rule is chosen.
- **Resolution history:** 2026-12-01 open.
  2026-12-01 recheck `UI-DEP-WS2-B11-G1-R2` (decision revision 2): **resolved**. Only `DatabaseTimeout` and a guard elapse are tolerated. Verified: `not_applied` is `DatabaseTimeout` (`persistence_bound.rs:361`), a server lock or statement timeout maps to it (`adapters/persistence/mod.rs:171-175`), and an unresolved attempt is today `Conflict("… commit outcome unknown")`, which the adapter's `renew_io` will report as `DatabaseTimeout`. `renew_io` does not use `lapsed`, so a broken fence still returns `Ok(None)`.

## UI-DEP-WS2-B11-F3 — The last retry can end as `LeaseLost`, not `Persistence`

- **Classification:** actionable defect · low · correctness of the stated outcome.
- **Evidence:** for a 30 s lease the bounds are attempt 2 s, resolution 1 s, persistence deadline
  3 s, guard 3.5 s (`lease.rs`), so the latest renewal starts at 27 s. If that one hangs, its
  guard would elapse at 30.5 s, after `sleep_until(expires)`, which is earlier in the biased
  select: the stop is `LeaseLost` at 30 s with the renewal still in flight, not `Persistence`
  "no later than the old expiry". The two reasons release with different causes
  (`LeaseLost` against `StorageFailure`); whether they are charged differently was not read. The
  planned test "a hung renewal → … else `Persistence`" would pin the wrong reason for this case.
- **Required:** state which reason ends each sequence (fast errors; a hang at the last slot) and
  that the difference in release cause is intended or immaterial; pin both in the unit tests.
- **Resolution history:** 2026-12-01 open.
  2026-12-01 recheck `UI-DEP-WS2-B11-G1-R2` (decision revision 2): **resolved**. Verified in `recovery.rs`: both causes record retryable `workflow.interrupted` (`:220`) and differ in `stop_reason` only (`:249`). The tests pin which occurs.

## UI-DEP-WS2-B11-F4 — The database test does not exercise the property the change puts at risk

- **Classification:** actionable defect · low to medium · verification.
- **Evidence:** the planned competing-claimant test stalls one renewal, shows a second worker's
  `claim_io` returning `None` while the window holds, then lets the next renewal succeed. A claim
  on an unexpired processing job is refused before and after this change, so that assertion does
  not distinguish them. What D1 changes is how long a worker keeps running without confirmation.
  The decisive cases are: (1) renewals keep failing, the worker stops by its local expiry, and
  only then does a competitor's claim succeed — the first handler has been dropped before the
  second starts, and a late completion under the old fence is refused; (2) the run is cancelled
  while renewals fail (F1). Root `AGENTS.md` asks that a raised limit leave something that fails
  when it is approached: the warning line is not that; the unit test pinning the stop is, and a
  counter of tolerated failures would let it be watched in production.
- **Required:** add case 1 (and 2 once F1 is decided) to the plan; keep the stall-then-success
  case as the liveness half; say what, beyond a log line, fails or is measured when renewals
  start failing.
- **Resolution history:** 2026-12-01 open.
  2026-12-01 recheck `UI-DEP-WS2-B11-G1-R2` (decision revision 2): **resolved in the plan**: (f) renewals failing to the local stop with a competitor claiming only after the database expiry and the old fence's completion refused; (g) fail then land; (h) cancel during a stall. The claim that there is no metrics facility is wrong: see `UI-DEP-WS2-B11-F5`.

## UI-DEP-WS2-B11-F5 — Optional: the repository does have a metrics facility

- **Context:** 2026-12-01 · round `UI-DEP-WS2-B11-G1-R2` · decision `UI-DEP-WS2-B11-D1` revision 2 ·
  otherwise as the B11 entries.
- **Classification:** optional suggestion · low · architecture / records.
- **Evidence:** revision 2, point 4: "A metrics counter is not added: the repository has no
  metrics facility". `MonitoringService::increment_counter` exists
  (`src/domain/monitoring.rs:63`), and `WorkflowWorker` already holds `monitoring` and counts
  `workflow_guard_violations_total` in `fail_on_guard` (`worker.rs`). `supervise_io` does not
  receive it today. The repository rule ("say what now fails early, and keep that in CI") is met
  by the unit tests that pin the stop, so the counter is not required for the pass.
- **Suggested:** correct the sentence, and either count tolerated renewals through the worker's
  existing `monitoring` (for example by returning the count from `supervise_io`) or say the
  counter is declined to keep the change small.
- **Resolution history:** 2026-12-01 open (optional).

  2026-12-01 round `UI-DEP-WS2-B11-R1`: the sentence is corrected in TASK.md; the counter is declined with a reason (it would add a parameter to `supervise_io` and its ten callers). Accepted; closed.
## UI-DEP-WS2-B11-F6 — The batch review has no evidence manifest

- **Context:** 2026-12-01 · workflow `implement-opus-reviewed-2_4` · task [TASK.md](TASK.md) ("Gate
  result and implementation (B11)") · review [REVIEW.md](REVIEW.md) · batch B11 · stage batch
  review · round note `UI-DEP-WS2-B11-R1` in [agent-review-notes.md](agent-review-notes.md) ·
  reviewer claude-fable-5-2, effort requested medium (not observable) · phase `ws2` · worktree
  `/Users/mac02/orca/workspaces/openbot/ui-departments-2` · HEAD `51b379f3` · digest
  `fb607353c32872ca04f6592977bf372d9317d3bd8ad4c4216285ac1643b59d72` · gate `UI-DEP-WS2-B11-D1`
  revision 2.
- **Classification:** actionable defect · low · verification records. Not a defect of the code.
- **Evidence:** no `logs/UI-DEP-WS2-B11-R1.evidence.json` exists; the verification-contract
  reference asks for a manifest for each implementation review and for acceptance, and every
  earlier batch round of this phase had one. Retained are `b11-focused.txt` (1115 passed, 1
  ignored) and `b11-old-supervision-discrimination.txt` (5 failed, 2 passed); the unit-test run
  (12 passed), the database-test run (3 passed), fmt and Clippy have no retained output that the
  reviewer found, beyond their inclusion in the focused run. TASK.md has no acceptance mapping
  table for B11.
- **Required before acceptance:** a manifest for this digest listing the focused run, the
  discrimination run, the static checks, and the Doop document tests, database suite and stack
  budget as NOT EXERCISED until they have run; record files only, so the digest does not change.
- **Resolution history:** 2026-12-01 open.
  2026-12-01 recheck `UI-DEP-WS2-B11-R2` (digest `75b8468b…9946`): **fixed**. TASK.md has the B11-AC1…AC6 mapping and the corrected account of the old-code run; `logs/UI-DEP-WS2-B11-R2.evidence.json` validates against the digest (4 PASS, 1 NOT EXERCISED: AC6).

## UI-DEP-WS2-B11-F7 — Optional: two wordings

- **Context:** as `UI-DEP-WS2-B11-F6`.
- **Classification:** optional suggestion · low.
- **Evidence:** (a) test (h)'s doc comment says the run is cancelled "while a renewal is
  stalled"; the test cancels after the stalled renewal was released and aborted, before the
  retry. The property proved is the intended one (an unconfirmed renewal, then a revocation,
  seen at the retry). (b) `AppError::DatabaseTimeout` now has two meanings by operation: a
  definite not-applied everywhere else, "not confirmed, applied or not" for `lease.renew`. The
  port doc says so and `supervise_io` is the only production caller, so nothing misreads it
  today; a later caller that repeats a write on `DatabaseTimeout` would need to know.
- **Resolution history:** 2026-12-01 open (optional).
  2026-12-01 recheck `UI-DEP-WS2-B11-R2` (digest `75b8468b…9946`): (a) applied, a comment-only change; (b) accepted as stated in the port doc. Closed.
