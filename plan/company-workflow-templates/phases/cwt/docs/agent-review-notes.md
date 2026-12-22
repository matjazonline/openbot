# Agent review notes — company-workflow-templates, phase `cwt`

Workflow `implement-opus-reviewed-2_4`. Reviewer B entries; append-only.

## CWT-B1-G-R1 — architecture gate CWT-B1-G r1 (2026-12-21)

### Identity

- Workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review `REVIEW.md`, findings
  `agent-review-findings.md` (all in this directory). Batch 1 (schema, domain, service, storage),
  stage: architecture gate. Gated decisions G1–G6, inventories I1–I6, verification plan
  AC1.1–AC1.15, decision revision `CWT-B1-G r1`.
- Reviewer: **Opus 5.5 / xhigh** (user-authorized substitution for Fable / medium, which hit its
  usage limit). Phase `cwt`; worktree `/Users/mac02/orca/workspaces/openbot/review-code`, branch
  `review-code`.
- Phase start = review base = HEAD = `a87acfa44776aa14bf8bc5633b7079997f317ec9`; artifact digest
  `a03657bf59ebb6f23f872a014b13b5f13ff0a4caebd125a8d14c2aa80afd7c15` (exclusions
  `plan/company-workflow-templates/phases/cwt/docs`, `plan/company-workflow-templates/COORDINATION.md`;
  only untracked file outside them is the preserved learning
  `.trail/learnings/2026-12-21-archiving-a-finished-fix-review-plan-mac02.md`). No implementation
  diff exists.
- Decision copy `logs/CWT-B1-G-r1-decisions.md` sha256
  `f5af78c459093dd6af6ee65d96c99e99af37b0daca0843f8a41122c70d057eb7` confirmed; the TASK.md gate
  section (line 52 to end) is byte-identical to the copy's gate section (only the Identity table's
  reviewer row differs, recording this substitution).
- Coordination: `plan/company-workflow-templates/COORDINATION.md` revision 1, no notices, no
  plan-wide instructions; immutable copy `logs/CWT-B1-G-r1-coordination-r1.md` (sha256 923caf8f…349be).
  Freshness: digest, branch, HEAD and coordination revision checked at start and again before
  returning (see Outcome).

### Coverage and evidence (inspection only; no tests or builds run — design gate)

- Requirements read from the originals: plan README (D1–D10, data model, batch 1, watch-outs),
  root/`src`/`src/application`/`src/adapters/persistence` `AGENTS.md`.
- Authorization chain traced: `company_management_target` and `LifecycleAuthorizer::authorize`
  (`src/application/workflow/authorization.rs:120-326`), `require_management`
  (`ports/administration.rs:116`), `management_role_on` (`persistence/administration.rs:47-106`),
  `unit_management_role` / `any_unit_management_role` / `workflow_definition_management_role` /
  `heads_unit` (init schema 16553-16620, 22309-22345), `management::begin` /
  `authorize_target_on` (`persistence/workflow/management.rs`), `authorize_person_with_locks`,
  `authorize_company_admin_with_locks` (`persistence/workflow/authority.rs`),
  `company_invite::authority::start_with_accounts`. Finding: `ManagementTarget::Root` admits
  root-unit leads and deciding person sponsors → **CWT-B1-F1**.
- G3 lock protocol: confirmed `begin` locks only `users FOR SHARE`; the company row is locked
  `FOR NO KEY UPDATE` by `authorize_person_with_locks` inside `authorize_target_on`, before any
  template read in every G3 row; READ COMMITTED statements after the lock see every committed
  template write; no other writer of `workflow_templates` is planned (company deletion conflicts
  on the same row). The serialization claim holds; the README's attribution to
  `company_level_authority.rs:153` (`lock_team`) is inaccurate and G3 correctly re-attributes it.
- Replay: `copy_template_draft` (`routes/workflows/definitions.rs:471-535`) replays only on
  `Conflict`; with hard delete the service's template read fails first → **CWT-B1-F2**.
- Inventories checked by independent search:
  - I1: every `workflow_definitions` trigger/late ALTER in the init schema (owner FK/key + owner
    immutable trigger, managing-department FK/default/immutable triggers,
    `native_mcp_private_definition`, publication snapshot guard) — none touches the new columns.
    Schema-wide tests (`root_teardown_test_support.rs:205` company-row teardown,
    `persistence/mod.rs` timestamp check) will cover the new table automatically.
  - I2: `grep template_origin` over the repo (non-test hits: route summary/replay, UI header,
    `blueprint_bindings.rs` 45/75/285/1020, `provisioning_blueprint_tools.rs:479`,
    `workflow/reads.rs` 50/419/443, `rows.rs`, `application/workflow/reads.rs:60`,
    `definitions.rs` 80/490, schema 5613/6304) matches I2. No docs hit.
  - I3: `::saved(`, `from_template(`, `::copied(`, `.origin()` — matches I3 (plus
    `CompanyWorkflowDraft::revised`, internal carry, and `origin_json` as a reader).
  - I4: `VERSION_COLUMNS`/`VersionRow`/`read_publication`/`.publication(` and `trail callers
    read_version` — only bundle consumers and the publish replay (request equivalence); no draft
    comparison uses a version's origin. Holds.
  - I5: production writers of `workflow_definitions` are `insert_draft`, `save_draft_on` UPDATE
    and `native_mcp/registry.rs:133`; no SQL-function writer; no production DELETE. Holds.
- Error mapping: `From<TemplateError> for WorkflowError` (`routes/workflows/mod.rs:194-213`) and
  `DraftContent::check` (`lifecycle/contracts.rs:29-41`) give G5's statuses; D4/D7 conflicts and
  404s as the plan requires.
- Verification plan: checked against plan batch-1 checks and the repository's race harness
  (`competing_writes`/`WriteBarrier`, `managed_desk_test_support.rs:35-102`) → **CWT-B1-F3**;
  mapping completeness for D5/D9/D10 and the conditional SQLx gate → **CWT-B1-F4**.
- Data model: users are deletable (`user_lifecycle.rs:122`); agent-owned definitions and their
  versions can cascade away → **CWT-B1-F5**. Hard delete + keyed id → optional **CWT-B1-F6**.
- Assumptions challenged and accepted: copy authorization via `DefinitionCreation` (D1);
  `ListManaged` for list/read; `list`/`read` added to the service; no new `TemplateError`
  variant; version read outside the transaction is safe because versions are immutable and the
  source workflow is rechecked at commit; saving from an archived workflow's version; a template
  exposing a workflow's source to every unit manager is the plan's deliberate D1 choice (owner/
  admin publication), not a visibility bypass; no index beyond the PK (≤ 64 rows per company).
- Reviewed lightly: G4's application type layout (module privacy of `CompanyWorkflowDraft`
  fields, prepared-command constructors) — implementation detail for the batch review.
- Not exercised: no command beyond read-only inspection and the snapshot script was run; the
  verification plan is accepted or rejected as a plan, not as executed evidence.

### Outcome

- **Changes required** for decision revision `CWT-B1-G r1`.
- Actionable: CWT-B1-F1 (high, authorization), CWT-B1-F2 (medium, copy replay), CWT-B1-F3
  (medium, competing-claimant verification), CWT-B1-F4 (low, mapping completeness), CWT-B1-F5
  (low, data model/contract). Optional: CWT-B1-F6 (low).
- Recheck scope for r2: the revised G2 (and its persistence recheck), G3 copy-replay paragraph,
  G1/G4 summary source and rationale, and the revised verification rows; unchanged G1 schema
  shape, G3 lock protocol, I1–I5 and G5 can be reused unless the revision touches them.
- Freshness recheck before returning: see the dated line appended below.

### Process and instruction feedback

- Batch size: appropriate for one gate; the decisions were well traced and the inventories were
  accurate (I1–I5 independently reproduced), which made the review efficient.
- Gate necessity: justified (authorization model, concurrency protocol, schema).
- Defect origin: F1 originates in the plan's D1 wording and was carried into G2 as a stated
  invariant; F2 in G3's reuse of a replay pattern whose referenced object cannot disappear; F3/F4
  in the verification plan. None is an implementation error (no implementation yet).
- Candidate instructions (not adopted; evidence in the findings): (1) a decision naming who holds
  an authority cites the SQL predicate and lists every role it admits (`ManagementTarget::Root`
  admits root-unit heads) — F1; (2) a reused replay pattern lists every error a retry can hit
  before the key is consulted, per state of the referenced object — F2; (3) a competing-claimant
  row names the overlap mechanism (`competing_writes`) and asserts per-order outcomes — F3.

- 2026-12-21 12:34 CET freshness recheck before returning: branch `review-code`, HEAD
  `a87acfa44776aa14bf8bc5633b7079997f317ec9`, digest
  `a03657bf59ebb6f23f872a014b13b5f13ff0a4caebd125a8d14c2aa80afd7c15` (unchanged), decision copy
  sha256 f5af78c4…057eb7 (unchanged), TASK.md gate section still identical to the copy,
  COORDINATION.md revision 1 with no notices (unchanged). Findings saved in
  `agent-review-findings.md` (CWT-B1-F1…F6); round linked from `REVIEW.md`.

## CWT-B1-G-R2 — recheck of architecture gate CWT-B1-G r2 (2026-12-21)

### Identity

- Workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review `REVIEW.md`, findings
  `agent-review-findings.md`. Batch 1, stage: architecture-gate correction recheck by finding ID
  (CWT-B1-F1…F6). Reviewer **Opus 5.5 / xhigh** (user-authorized substitution). Phase `cwt`;
  worktree `/Users/mac02/orca/workspaces/openbot/review-code`, branch `review-code`.
- Decision revision `CWT-B1-G r2`: TASK.md section "Batch 1 — architecture gate CWT-B1-G, revision
  r2" (line 52 to end), byte-identical to `logs/CWT-B1-G-r2-decisions.md` (sha256
  `5573d2842b846a4106eec18cfcc54b617d40d570bfc3bbf2836482802a89eb58`, confirmed). r1 copy
  unchanged (f5af78c4…057eb7).
- Codebase pin unchanged: HEAD = review base = `a87acfa44776aa14bf8bc5633b7079997f317ec9`, digest
  `a03657bf59ebb6f23f872a014b13b5f13ff0a4caebd125a8d14c2aa80afd7c15`, same exclusions; confirmed at
  start. Coordination `COORDINATION.md` revision 1, no notices (copy
  `logs/CWT-B1-G-r1-coordination-r1.md` still applies).

### Coverage and evidence (inspection only; nothing executed but the snapshot script)

- F1: read G2 r2, the change table, G3, risk prompts and AC1.16; checked the membership source
  (`participant.rs:717-730`, `membership_of` role), `authorize_company_admin`
  (`workflow/authority.rs:56-75`), and that `LifecycleAuthorizer` is the only production
  `WorkflowAuthorization` (others are test doubles). Rule fixed; stale "Root" wording remains in
  G3 (preamble, create/update/delete rows) and the Trust risk prompt.
- F2: traced the service-level replay: `CopyTemplate` → `DefinitionCreation` →
  `workflow_definition_management_role` for an existing keyed definition
  (`administration.rs:54-61`), `existing_draft` over `read_draft` before the template read, and the
  insert-Conflict re-check (`write_error`, `workflow/mod.rs:180-189`). Fixed; the concurrent
  double-submit branch has no AC row.
- F3: traced each race row through `competing_writes`/`wait_until_blocked_by` and the lock modes
  (`LOCK … IN SHARE MODE` vs INSERT/UPDATE/DELETE row-exclusive; `companies FOR NO KEY UPDATE` held
  by the first writer). AC1.12/13/14 now discriminate the named failures; AC1.9 runs both orders
  but drops delete without a disposition.
- F4, F5: new rows and G1/G4 text checked against the finding's required corrections. Fixed.
- F6: `created_at` + `revision` check and AC1.21 checked; create-after-delete disposition recorded.
  Closed.
- New in r2 and checked for regressions: G5 rows (copy-key conflict; non-admin NotFound), I7
  (reuse of `authorize_company_admin` and `administers_company`), Concurrency prompt, G4 port
  method `existing_draft`. No new defect beyond the residuals.
- Reused from R1 unchanged: G1 schema shape, the company-row serialization argument, I1–I5, G5's
  original rows, G6.

### Outcome

- **Changes required (narrow) for `CWT-B1-G r2`.** Open, all low and actionable: CWT-B1-F1
  (stale "Root" commit-time wording in G3 and the Trust prompt contradicts G2), CWT-B1-F2 (no row
  for the concurrent copy double-submit branch), CWT-B1-F3 (AC1.9 drops delete without a
  disposition). Fixed: CWT-B1-F4, CWT-B1-F5. Closed: CWT-B1-F6.
- An r3 limited to those text/row edits can be rechecked by finding ID without re-reviewing the
  rest of r2.

### Process and instruction feedback

- The r2 change table keyed by finding made the recheck fast and precise.
- Residuals come from a partial rewrite: G2 was rewritten, but the G3 protocol table and the risk
  prompt that restate the same commit-time check were not. Candidate (scope: gate revisions):
  "When a revision changes a decision, grep the whole gate section for the old term (here
  `Root`/`authorize_target_on`) and update every restatement." Evidence: CWT-B1-F1 R2 update.
- Fix-direction rows: two parts of R1 fix directions (F2's concurrent branch, F3's delete case)
  were dropped without a disposition, which `references/verification-contracts.md` already
  forbids; no new instruction proposed.

- 2026-12-21 12:41 CET freshness recheck before returning (R2): branch `review-code`, HEAD
  `a87acfa4…`, digest `a03657bf…c15` unchanged; r2 copy sha256 5573d284…eb58 and TASK.md r2
  section unchanged; COORDINATION.md revision 1, no notices. F1–F6 updates saved in
  `agent-review-findings.md`; round linked from `REVIEW.md`.

## CWT-B1-G-R3 — recheck of architecture gate CWT-B1-G r3 (2026-12-21)

### Identity

- Workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review `REVIEW.md`, findings
  `agent-review-findings.md`. Batch 1, stage: architecture-gate correction recheck by finding ID
  (CWT-B1-F1, F2, F3 residuals from CWT-B1-G-R2). Reviewer **Opus 5.5 / xhigh** (user-authorized
  substitution). Phase `cwt`; worktree `/Users/mac02/orca/workspaces/openbot/review-code`, branch
  `review-code`.
- Decision revision `CWT-B1-G r3`: TASK.md section "Batch 1 — architecture gate CWT-B1-G, revision
  r3" (line 52 to end), byte-identical to `logs/CWT-B1-G-r3-decisions.md` (sha256
  `adf65e95cf1f70a3a3c92028ca09fccda36cd023aa383de1a1838bf15ac55809`, confirmed); r1/r2 copies
  unchanged (f5af78c4…, 5573d284…).
- Codebase pin unchanged: HEAD = review base = `a87acfa44776aa14bf8bc5633b7079997f317ec9`, digest
  `a03657bf59ebb6f23f872a014b13b5f13ff0a4caebd125a8d14c2aa80afd7c15`, same exclusions; confirmed at
  start. Coordination revision 1, no notices.

### Coverage and evidence (inspection only; nothing executed but the snapshot script)

- Diffed the r2 and r3 gate sections: the only changes are the r3 note, G3's opening paragraph,
  G3's create/update/delete rows, the Trust risk prompt, AC1.9's coverage text and new AC1.22 —
  matching the coordinator's change list; no other decision text changed.
- F1: grep of the r3 section for `Root`/`authorize_target_on` — every remaining hit is a correct
  use (F1 history, G2's explanation of why `Root` is not used, `authorize_target_on` for
  `Definition(source)`/`DefinitionCreation`). Closed.
- F2: traced AC1.22 through the service replay, the company lock, `management_role_on`
  (`DefinitionCreation` for an existing definition) and `write_error`; its assertions fail if the
  insert-conflict re-check is missing. Closed.
- F3: AC1.9 coverage now includes delete; the copy rationale matches `management_role_on`'s
  `DefinitionCreation` branch. Closed.
- Everything else in r3 is r2 unchanged and was covered by CWT-B1-G-R1/R2 (schema, lock protocol,
  inventories I1–I7, G4–G6, AC1.1–AC1.21); reused without re-review.

### Outcome

- **PASS for decision revision `CWT-B1-G r3`.** No open findings: CWT-B1-F1, F2, F3 closed in this
  round; F4, F5 fixed (decision level) in R2; F6 closed in R2.
- Basis: decision text and its traced code paths at HEAD `a87acfa4` / digest `a03657bf…c15`. This
  pass accepts the verification plan (AC1.1–AC1.22), not execution of its tests; every row stays a
  gap until the batch review sees its evidence. Carried to the batch review: the actual
  `WriteBarrier` chosen for the demotion-first order in AC1.9, the AC1.21 interleaving mechanism,
  and that the fixtures for AC1.9/AC1.16 keep the demoted admin out of unit roles and make the
  root lead a real root-unit head.

### Process and instruction feedback

- Three rounds for one gate: R1 found substantive defects; R2's residuals were a partial rewrite
  (restatements not updated) and two dropped fix-direction parts; R3 closed them. The candidate
  instruction recorded in R2 (grep the gate for the old term when a decision changes) is supported
  by this sequence; no further candidate.

- 2026-12-21 12:43 CET freshness recheck before returning (R3): HEAD `a87acfa4…`, digest
  `a03657bf…c15` unchanged; r3 copy sha256 adf65e95…5809 and TASK.md r3 section unchanged;
  COORDINATION.md revision 1, no notices. F1–F3 updates saved; round linked from `REVIEW.md`.

## CWT-B1-R1 — batch 1 review (IN PROGRESS, 2026-12-21)

- Started: digest `18adefbc34bdd3630322d1bb56699a373cb511b36f1c34da49dadf39387120f7` confirmed at
  HEAD `a87acfa4` (branch `review-code`), same exclusions; coordination revision 1, no notices.
  Gate CWT-B1-G r3 (passed in CWT-B1-G-R3). Outcome appended when the round completes.
- (working, 13:3x) Reviewer reruns on the frozen tree (binary `open_bots-f2b4b533029475d8`
  confirmed current by `cargo test --locked --offline --lib --no-run`, 0.52 s, no compile; fresh
  `openbot_cwt_review` + per-test own databases): `logs/CWT-B1-R1-reviewer-company-templates.txt`
  19/19 PASS (all `company_templates_` incl. AC1.10, plus AC1.20);
  `logs/CWT-B1-R1-reviewer-schema-wide.txt` 18/18 PASS (timestamp/index/legacy schema-wide,
  three company-teardown tests, shipped `workflow_templates_*` and `template_copies_replay_by_key`).
  Observation: A's `B1-author-company-templates-run1.txt` (13:09:51, 6284 tests) predates source
  edits at 13:10:44–47 (company.rs, company_templates.rs, tests); later logs use the 6286-test
  binary built 13:12:57.

### CWT-B1-R1 — completed entry (2026-12-21)

#### Identity

- Workflow `implement-opus-reviewed-2_4`; task `TASK.md` ("Check results → Batch 1", "Batch 1
  verification mapping — actual tests", "Batch 1 diff notes"), review `REVIEW.md`, findings
  `agent-review-findings.md`. Batch 1 (schema, domain, service, storage), stage: batch review.
  Reviewer **Opus 5.5 / xhigh** (user-authorized substitution). Phase `cwt`; worktree
  `/Users/mac02/orca/workspaces/openbot/review-code`, branch `review-code`.
- Phase start = review base = HEAD `a87acfa44776aa14bf8bc5633b7079997f317ec9`; the batch is the
  whole uncommitted delta (19 modified + 4 new files); digest
  `18adefbc34bdd3630322d1bb56699a373cb511b36f1c34da49dadf39387120f7`, exclusions
  `plan/company-workflow-templates/phases/cwt/docs`, `plan/company-workflow-templates/COORDINATION.md`;
  preserved untracked `.trail/learnings/2026-12-21-archiving-a-finished-fix-review-plan-mac02.md`
  ignored. Gated decisions CWT-B1-G r3 (`logs/CWT-B1-G-r3-decisions.md`). Coordination revision 1,
  no notices. Author manifest `logs/CWT-B1-R1.evidence.json` (checker: valid, 10 PASS, 1 NOT
  EXERCISED).

#### Coverage and evidence

- Read every changed and new file in full (`git diff` + the four new files): init schema (table,
  CHECK, late FK), `CompanyTemplateId`, `WorkflowOperation::ManageTemplates` early return in
  `LifecycleAuthorizer`, `DraftOrigin`/`CompanyWorkflowDraft`, `company.rs` service and port,
  `company_templates.rs` persistence, `rows.rs`/`definitions.rs`/`reads.rs` mappings, services
  wiring, both test files, the blueprint and native-MCP tests, `WriteBarrier` additions.
- Checked against D1–D10, plan batch 1 steps 1–5 and checks, and G1–G6/I1–I7 r3:
  - Authorization: membership owner/admin at the service (`administers_company`, verified source
    `participant.rs:717-730`), `authorize_company_admin` at commit for create/update/delete,
    `authorize_target_on(Definition(source))` when saving, `DefinitionCreation` for copy; every
    service call authorizes before any read (nil-id `BadRequest` checks precede it and read
    nothing).
  - Concurrency: every write takes `companies FOR NO KEY UPDATE` before its count/revision/row
    read; update/delete conditional on `revision = expected`, split Conflict/NotFound after;
    copy compares `revision` and `created_at` under the lock; replay before the count (create)
    and before the template read and again on insert `Conflict` (copy).
  - Provenance: `origin_json` writes shipped origins only (versions get none);
    `company_origin_columns` binds the new columns, appended at the end of the `INSERT`; the
    draft `UPDATE` leaves them; `DraftRow`/`DefinitionRow` decode both and reject mixed/partial
    rows; no `.origin().is_some()`-style reader changed meaning (searched); only `read_draft`
    uses `DraftRow`/`DRAFT_COLUMNS`.
  - Bounds: `DraftContent::check` before rebase; DB CHECKs mirror; Rust `trim` is stricter than
    `btrim`, so no CHECK error escapes; list ≤ 64 rows without source; LEFT JOIN for the source
    workflow.
- Tests traced to their decisive assertions (not just names): AC1.2 (zero reads for outsider and
  member, all six operations), AC1.9 (both harness orders; demotion via `clear_role(Admin)` on
  root, `DepartmentRoles` barrier), AC1.12/13/14/22 (`competing_writes` on own databases; second
  writer observed waiting on the first backend), AC1.16 (real root lead), AC1.17/18 (edit,
  publish, archive, delete keep provenance; version origin NULL), AC1.20 (procedure binding
  applies and the exported document re-plans to zero operations), AC1.21 (`Recreating` wrapper
  forces delete+recreate; the `created_at` check is what fails the copy).
- Executed by the reviewer on the frozen tree (fresh `openbot_cwt_review` + per-test own
  databases; binary current): `logs/CWT-B1-R1-reviewer-company-templates.txt` 19/19 PASS;
  `logs/CWT-B1-R1-reviewer-schema-wide.txt` 18/18 PASS (schema-wide timestamp/index/legacy
  checks, three company-teardown tests, shipped template tests). Inspected only: author
  regression logs g1–g4 (6,286-test binary), fmt/check/source_modules logs, fresh-migrate log.
  Not exercised: SQLx metadata gate (no `query!` macro — confirmed none added).
- Lightly reviewed: the exact lock path of `clear_role` (relied on the harness observing the
  wait and the passing run rather than tracing department use cases).
- Stand-in limits accepted: unit doubles prove ordering/bounds only; `Recreating` stands in for a
  concurrent delete+create window.

#### Outcome

- **Changes required (records only).** Actionable: **CWT-B1-F7** (low) — the manifest's main AC
  log predates the 13:10 source edits; replace or add evidence from the frozen tree. Optional:
  **CWT-B1-F8** (low) — copy does not retry the replay when its insert finds the template
  deleted (narrow three-way race).
- No code defect found against D1–D10 or gate r3. A recheck of F7 needs only the updated
  manifest/TASK record; the digest is unaffected (records are excluded).
- Carry forward to batches 2–3: the `templates.rs` module comment already says copying "either
  kind" is behind the JSON and UI copy routes — true only once batches 2–3 add the company
  routes; the gate's port-method names differ from the code (`list_company_templates`,
  `company_template`, `published_version_content`, `keyed_copy_draft`,
  `insert_company_template`, `update_company_template`, `delete_company_template`,
  `insert_company_template_copy`) and the diff notes do not say so.

#### Process and instruction feedback

- Batch size was right for one review; the r3 gate made the implementation easy to check.
- Defect origin: F7 is an author evidence-procedure slip (formatter after the evidence run), not
  a gate or code defect. Candidate instruction recorded in F7.
- Freshness recheck before returning (CWT-B1-R1): HEAD `a87acfa4…`, digest
  `18adefbc34bdd3630322d1bb56699a373cb511b36f1c34da49dadf39387120f7` unchanged after the reviewer
  runs; COORDINATION.md revision 1, no notices.

## CWT-B1-R2 — batch 1 correction recheck (2026-12-21)

### Identity

- Workflow `implement-opus-reviewed-2_4`; task `TASK.md` ("Batch 1 corrections after
  CWT-B1-R1"), review `REVIEW.md`, findings `agent-review-findings.md`. Batch 1, stage: correction
  recheck by finding ID (CWT-B1-F7, CWT-B1-F8) plus the affected copy path. Reviewer **Opus 5.5 /
  xhigh** (user-authorized substitution). Phase `cwt`; worktree
  `/Users/mac02/orca/workspaces/openbot/review-code`, branch `review-code`.
- Base = HEAD `a87acfa44776aa14bf8bc5633b7079997f317ec9`; digest
  `1a9f0ba0dd319b5744431b348c61ea7fa6ff81a75e666472de665f311b9cbd7f` (same exclusions) confirmed
  at start. Correction delta vs `18adefbc…`: three files modified at 13:27:10 (mtimes; every other
  batch file unchanged since 13:10:47): `company_templates.rs`, `company_templates_tests.rs`,
  `templates.rs`. Gate CWT-B1-G r3 unchanged. Coordination revision 1, no notices. Author
  manifest `logs/CWT-B1-R2.evidence.json` (checker: valid, 10 PASS, 1 NOT EXERCISED).

### Coverage and evidence

- F7: cause recorded in TASK.md; the new author log is later than every source edit and the
  binary; the manifest points AC rows at it. Closed.
- F8: read the new in-transaction check in `insert_company_template_copy` and its place in the
  service's Conflict branch (`company.rs:479-490`). Re-traced the affected copy behaviour:
  AC1.22 now resolves through the new check rather than the primary key; AC1.14 delete-first,
  AC1.9 demotion-first copy, AC1.21 recreate and AC1.19 replays keep their outcomes; the new test
  fails without the check. Closed.
- Module comment in `templates.rs` no longer claims routes for company copies (R1 carry-forward
  resolved). Port-name mapping vs the gate is now recorded in TASK.md.
- Executed by the reviewer on the frozen tree (binary confirmed current by `--no-run`, 0.62 s;
  fresh `openbot_cwt_review` + per-test own databases): `logs/CWT-B1-R2-reviewer-company-templates.txt`
  22/22 PASS (all 20 `company_templates_` tests, AC1.20, shipped `template_copies_replay_by_key`
  and `workflow_templates_stale_missing_colliding_and_revoked_copies_do_not_overwrite`);
  `logs/CWT-B1-R2-reviewer-fmt-check.txt` (`cargo fmt --all -- --check`, exit 0).
- Reused from R1 (unaffected by the delta — no schema, shipped-path or module-root change):
  reviewer schema-wide/teardown run `logs/CWT-B1-R1-reviewer-schema-wide.txt`, author regression
  logs g1–g4, `source_modules` log, fresh-migrate log; the rest of the R1 code review.

### Outcome

- **PASS for digest `1a9f0ba0dd319b5744431b348c61ea7fa6ff81a75e666472de665f311b9cbd7f`.** No open
  findings for batch 1 (F1–F8 closed or fixed). Residual non-blocking observation: the manifest's
  fmt entry cites the pre-correction fmt log; the reviewer's fmt check of the frozen tree covers it.

### Process and instruction feedback

- The correction round was well scoped: three files, a recorded cause, and fresh evidence after
  formatting. No new candidate instruction beyond the one recorded in CWT-B1-F7.
- 13:34 CET freshness recheck before returning (CWT-B1-R2): HEAD `a87acfa4…`, digest
  `1a9f0ba0…cbd7f` unchanged after the reviewer runs; COORDINATION.md revision 1, no notices.

## CWT-B2-R1 — batch 2 (JSON API) batch review (2026-12-21)

- **Identity:** workflow `implement-opus-reviewed-2_4`; stage batch review; reviewer B, Opus 5.5 /
  xhigh (user-authorized substitution for Fable / medium); worktree
  `/Users/mac02/orca/workspaces/openbot/review-code`, branch `review-code`, HEAD `a87acfa4`;
  digest `7c4dc9898a40cc853b7cb199d7a27bb823f4b0cd82aaa0a2dfcf775b958daf06` (matched at start);
  coordination revision 1, no notices. No gate for this batch.
- **Requirements read from originals:** plan README batch 2 table and focused checks, D6 key
  domains, batch 1 step 5 (summary field); `src/adapters/http/AGENTS.md` (body limits, foreign-id
  probe for every new detail/mutation route, tracing); `src/AGENTS.md`; root `AGENTS.md`.
- **Code read:** `routes/workflows/company_templates.rs` (all), `company_template_tests.rs` (all),
  diffs of `mod.rs`, `definitions.rs`, `tests.rs`, `tenancy_tests.rs`; service
  `CompanyTemplateService::{create, update, saved_version}` (`company.rs:311-406, 522-540`) to trace
  what the handlers lean on; `BODY_LIMIT` layer (`mod.rs:49, 162`).
- **Checked and found sound:** six routes and methods match the table; bodies and the delete query
  are `deny_unknown_fields`; create/copy 201 vs 200 from the service's `created`; delete 204;
  update returns the new revision; read adds `source`, list omits it; list fields include
  `source_workflow_id`, `source_version_id`, `updated_at`; key domains `workflow.company_template`
  and `workflow.company_template_copy` per D6, company-scoped by `keyed_id`, distinct from
  `workflow.template_copy`; handlers do no reads before the service authorizes (only key/revision
  parsing → 400); the routes sit under the 2 MiB `DefaultBodyLimit` layer; no tracing of bodies;
  `pub(in routes)` helpers return plain values (`(bool, CompanyTemplate)`, `CopiedTemplate`) usable
  by a batch 3 form handler. Role test covers owner, admin, unit lead (404 on manage), member and
  outsider (404 everywhere); replays, key reuse 409, stale revisions 409, revision 0 400, copy
  retry after delete 200, summary field on list and read, null on the source workflow.
- **Findings:** CWT-B2-F1 (low, actionable, test): update's tenancy probe sends a foreign
  `version_id`, so the 404 is the version lookup's (`saved_version` → `missing_version`) and the
  foreign template id on update is never reached; no batch 1 test covers it either. CWT-B2-F2
  (low, optional): summary key `template_id` vs plan `{id, revision}`.
- **Evidence:** author manifest `logs/CWT-B2-R1.evidence.json` validated (`check-evidence.py`, 9
  PASS / 1 NOT EXERCISED; identity only). Author logs written 13:54–13:55, after the last source
  edit (13:50:53); test binary `open_bots-f2b4b533029475d8` built 13:54:17 and confirmed current by
  `cargo test --locked --offline --lib --no-run` (no rebuild). Reviewer reruns on fresh
  `openbot_cwt_review`: `logs/CWT-B2-R1-reviewer-workflow-routes.txt` (`routes::workflows::tests::`
  + `routes::workflows::definitions`: 53 passed, 1 pre-existing ignore, incl. all 4
  `company_template_tests` and both `tenancy_tests`); `logs/CWT-B2-R1-reviewer-transport-boundary.txt`
  (passed, rg 14.1.1 via the scratchpad wrapper, script read first);
  `logs/CWT-B2-R1-reviewer-fmt-check.txt` (exit 0). UI regression groups not rerun (UI files
  untouched); relied on author logs g2–g4.
- **Outcome:** **Changes required (test only)** — CWT-B2-F1. Production code accepted as is.
- **Process feedback:** the author's AC2.6 row claimed "another tenant's valid template id … 404"
  for every route; a probe carrying two foreign ids cannot show which one was refused. Instruction
  candidate recorded on CWT-B2-F1; not authorized to edit instructions.
- 14:01 CET freshness recheck before returning (CWT-B2-R1): branch `review-code`, HEAD `a87acfa4`, digest
  `7c4dc989…daf06` unchanged after the reviewer runs; COORDINATION.md revision 1, no notices.

## CWT-B2-R2 — batch 2 correction recheck (2026-12-21)

- **Identity:** stage batch correction recheck by finding ID; reviewer B, Opus 5.5 / xhigh
  (user-authorized substitution); branch `review-code`, HEAD `a87acfa4`; digest
  `6b219e7d033450c6e031d9458d72c17f189dfe96bf3403a3eac64be5af019706` (matched at start);
  coordination revision 1, no notices.
- **Delta verified:** the only source file newer than the R1 reviewer logs is
  `src/adapters/http/routes/workflows/tenancy_tests.rs` (14:02:32): the `company_templates.update`
  probe sends `"version_id": null` with a comment. Read TASK.md "Batch 2 corrections after
  CWT-B2-R1".
- **CWT-B2-F1:** closed. Traced `CompanyTemplateService::update` (`company.rs:351-406`) and
  `update_company_template` / `unmatched_on` (`company_templates.rs:87-104, 235-276`): with no
  version, the owner's request reaches the company-scoped `UPDATE … WHERE company_id = $1 AND id =
  $2 AND revision = $3`; zero rows → scoped `EXISTS` → `missing_company_template` → 404. Other
  refusals would not be 404 (content 422, auth passes for the owner), so the exact-404 assertion
  now names the template id.
- **CWT-B2-F2:** declined with reason (consistency with the routes' `template_id`; batch 4 docs).
  Accepted; closed.
- **Evidence:** manifest `logs/CWT-B2-R2.evidence.json` validated (9 PASS / 1 NOT EXERCISED).
  Binary `open_bots-f2b4b533029475d8` built 14:04:45 after the 14:02:32 edit, confirmed current by
  `cargo test --locked --offline --lib --no-run`. Author log `B2-R2-author-routes.txt` 14:04:55
  (7/7). Reviewer reruns on fresh `openbot_cwt_review`:
  `logs/CWT-B2-R2-reviewer-routes-tenancy.txt` (company_template_tests + tenancy_tests, 6/6) and
  `logs/CWT-B2-R2-reviewer-fmt-check.txt` (exit 0).
- **Outcome:** **PASS** for batch 2 at digest `6b219e7d…19706`. No open findings.
- **Process feedback:** the author reused an existing log name for the rerun after a failed edit
  (the superseded run was overwritten). Disclosed and harmless here because the surviving log
  postdates the edit and the binary, but a new name per run keeps the superseded evidence
  inspectable.
- 14:07 CET freshness recheck before returning (CWT-B2-R2): branch `review-code`, HEAD `a87acfa4`, digest
  `6b219e7d…19706` unchanged after the reviewer runs; COORDINATION.md revision 1, no notices.

## CWT-B3-R1 — batch 3 (UI) batch review (2026-12-21)

- **Identity:** stage batch review; reviewer B, Opus 5.5 / xhigh (user-authorized substitution
  for Fable / medium); branch `review-code`, HEAD `a87acfa4`; digest
  `ab05bb8e2c8e79bcf6d839473b23e795618a3f29d46ed18503ef67b92e5e8f18` (matched at start);
  coordination revision 1, no notices. No gate for this batch.
- **Requirements read from originals:** plan README "Batch 3: UI" (copy text, controls, form,
  header, routes/`WRITE_ROUTES`, refusals, copy check, focused checks), D2/D3; 
  `src/adapters/http/AGENTS.md` (foreign-id probes, escaping); `src/adapters/http/pages/AGENTS.md`
  (progress feedback, controls read at submit, escaping by context); `src/AGENTS.md`.
- **Code read:** new `pages/workflow_authoring/company_templates.rs`,
  `ui/authoring/company_templates.rs`, `ui/authoring/company_template_tests.rs` (all); diffs of
  `pages/workflow_authoring/{mod,versions}.rs`, `ui/mod.rs`, `ui/authoring/{mod,library,versions,
  editor,bindings,sample,tests}.rs`; batch 1/2 touch points (`CompanyTemplateSummary`/`SavedFrom`,
  `SUMMARY_COLUMNS` + all-or-none `restore`, `saveable_version`, `summary_json`);
  `managed_company` / `administered_company` / `administers_company`
  (`use_cases/company.rs:288-336`, `company_member.rs:88`); banner helpers (`status_banner`,
  `form_error_banner` escape); CSRF test `access_tests.rs:278`; editor connection chooser
  (`editor.rs:433-515`); `workflow_versions` NOT NULL columns (schema 6328).
- **Checked and found sound:**
  - Copy text matches the plan word for word: heading, subtitle, empty state, "New template",
    "Replace <title> (revision n)", both header states. The note was rewritten after the copy
    check, and the new wording agrees with D2 and with the editor's "Connections for the draft's
    tools" chooser that a fresh MCP copy shows.
  - The owner/admin hints agree with `ManageTemplates` (`administers_company` both ways).
  - A lead or member can't use a forged request to reach anything:
    - the form GET runs `ManageTemplates` before reading the version;
    - a replace save goes through `update`, which also authorizes first;
    - a member is stopped by `unit_company`.
  - `refusal` re-renders Conflict, NotFound, BadRequest and Diagnostic; anything else becomes an
    error page. `target` parsing refuses malformed values with 400.
  - The header read uses `ListManaged`, the same `AnyUnit` rule as the pane's `unit_company`, so
    "deleted" cannot be shown because the viewer lacks access.
  - Every new interpolation is escaped for its context: text, attribute, textarea, banners.
  - Routes are static next to `{workflow_id}`, and the mount test passes. The four POSTs are in
    `WRITE_ROUTES`.
  - The busy labels use classes present in `assets/app.css`, with `hx-disabled-elt`, and a
    confirm on delete. The target radio is read from the form at submit (`autocomplete="off"`,
    no client mirror).
  - `saved_from` is all-or-none over NOT NULL columns, the JSON keeps `source_workflow_id`, and
    D2/D3 are unchanged.
- **Findings:** CWT-B3-F1 (low, actionable, test): no foreign-tenant probe on the five new
  workspace routes. CWT-B3-F2 (low, optional): hostile test misses the saved-from title and
  description sinks.
- **Evidence:**
  - The author manifest `logs/CWT-B3-R1.evidence.json` passed `check-evidence.py` (8 PASS / 1 NOT
    EXERCISED); it checks file identity only.
  - Freshness: the last source edit was 14:34:54 and the binary was built at 14:37:19
    (`--no-run` confirms it is current). `B3-author-run3`, fmt-run2 and check-run2 come after
    both. g1-run2 (14:34:30), g3-run2 (14:33:24) and transport-run1 come after the last
    production edit (14:29:33) but before the final test-file edit. g2-run1 (14:28:42) comes
    before the versions.rs busy-label edit, as TASK says.
  - My reruns on the final binary and a fresh `openbot_cwt_review`:
    - `logs/CWT-B3-R1-reviewer-workflow-ui-routes-pages.txt` (`routes::workflows::`,
      `adapters::http::pages::`, `company_template`): 431 passed, 7 ignores that were already
      there, covering all new UI tests, the CSRF test and the batch 1/2 company-template tests.
    - `logs/CWT-B3-R1-reviewer-transport-boundary.txt`: passed.
    - `logs/CWT-B3-R1-reviewer-fmt-check.txt`: exit 0.
  - Not exercised: no browser run of the htmx swaps; batch 4 covers that.
- **Outcome:** **Changes required (test only)**, for CWT-B3-F1. The production code is accepted
  as is.
- **Process feedback:** each run had its own log name and superseded runs were kept and explained,
  which made the freshness check quick.
- 14:46 CET freshness recheck before returning (CWT-B3-R1): branch `review-code`, HEAD `a87acfa4`, digest
  `ab05bb8e…e8f18` unchanged after the reviewer runs; COORDINATION.md revision 1, no notices.

## CWT-B3-R2 — batch 3 correction recheck (2026-12-21)

- **Identity:** stage batch correction recheck by finding ID; reviewer B, Opus 5.5 / xhigh
  (user-authorized substitution); branch `review-code`, HEAD `a87acfa4`; digest
  `11a2f6c32e2af6c8f62238b37113a26c28fee0b9c074a358668d5d6e9d4b94d6` (matched at start);
  coordination revision 1, no notices.
- **Delta verified:** the only file newer than the R1 reviewer logs is
  `ui/authoring/company_template_tests.rs` (14:47:27). I read TASK.md "Batch 3 corrections after
  CWT-B3-R1".
- **CWT-B3-F1:** closed. I read `company_templates_ui_foreign_ids_reach_nothing` and traced each
  probe through the handlers and the service:
  - the stranger owns `f.other`, so `unit_company`, `ManageTemplates` and `ManageDefinition` of
    their own version pass, and each request is decided by the foreign id;
  - a scoping regression would show as success text, a revision bump, a template or an extra
    draft in `f.other`, and the test asserts all of these.
- **CWT-B3-F2:** closed, adopted. The hostile source title and description now reach every new
  sink, and each is asserted escaped.
- **Evidence:**
  - The manifest `logs/CWT-B3-R2.evidence.json` passed `check-evidence.py` (8 PASS / 1 NOT
    EXERCISED).
  - The binary was built at 14:50:14, after the 14:47:27 edit, and `--no-run` confirms it is
    current. The author's run (14:50:37, 31/31) comes after both.
  - My reruns on a fresh `openbot_cwt_review`:
    - `logs/CWT-B3-R2-reviewer-ui-company-templates.txt`: company-template UI tests plus
      `access_tests`, 11/11.
    - `logs/CWT-B3-R2-reviewer-fmt-check.txt`: exit 0.
  - The R1 regression reruns cover the unchanged production code.
- **Outcome:** **PASS** for batch 3 at digest `11a2f6c3…94d6`. No open findings.
- **Process feedback:** none new.
- 14:52 CET freshness recheck before returning (CWT-B3-R2): branch `review-code`, HEAD `a87acfa4`, digest
  `11a2f6c3…94d6` unchanged after the reviewer runs; COORDINATION.md revision 1, no notices.

## CWT-B4-R1 — batch 4 (docs, end-to-end replay) review (2026-12-21)

- **Identity:** stage batch review; reviewer B `reviewer-cwt` (started on Claude Opus 5.5 High,
  switched mid-review by coordinator to Gemini 4 Neon High); branch `review-code`, HEAD `a87acfa4`;
  digest `2ac2916f4252f0ef843d35c88b5d18ff561d2af69c81f58d79ad0bd82063d7a2` (matched at start);
  coordination revision 2, no notices. No architecture gate for this batch.
- **Requirements read from originals:** plan README "Batch 4: docs, end-to-end replay, release",
  decisions D1–D10, watch-outs; `REVIEW.md` CWT-B2-F2 disposition (`company_template: {template_id, revision}`);
  `AGENTS.md` ("Docs and UI copy state what is enforced"); `src/adapters/http/AGENTS.md`.
- **Files and code checked:**
  - Full diff of `docs/workflow-language-v1.md`, `docs/workflow-operations.md`,
    `docs/agent-builder-context.md`, `docs/blueprints.md`.
  - Full read of `src/adapters/http/routes/workflows/ui/authoring/company_template_e2e_tests.rs`
    and its wiring at `company_template_tests.rs:763-764`.
  - Verified doc claims directly against code: `src/application/workflow/authorization.rs`,
    `src/adapters/persistence/administration.rs`, `migrations/20260817000000_init_schema.sql`
    (`any_unit_management_role`, `default_unit`), `src/adapters/persistence/department_unit_head_tests.rs`
    (`default_unit_shared_matrix_across_knowledge_resources_and_workflows`),
    `src/application/workflow/templates.rs`, `src/application/workflow/templates/catalogue.rs`,
    `src/application/workflow/templates/company.rs`,
    `src/adapters/persistence/workflow/company_templates.rs`,
    `src/adapters/http/routes/workflows/{mod,definitions,company_templates}.rs`,
    `src/adapters/http/routes/workflows/ui/authoring/mod.rs`,
    `src/adapters/http/pages/workflow_authoring/{mod,company_templates}.rs`.
- **Checked and found sound:**
  - `docs/workflow-language-v1.md`: accurately removes the outdated test-only/no-endpoint claims
    for shipped templates, states `PostgresPersistence` + production JSON/UI routes, and covers
    D1–D10 accurately (including `ManageTemplates` membership check vs `Root`, `ListManaged` vs
    `CopyTemplate`/`DefinitionCreation`, `MAX_COMPANY_TEMPLATES = 64`, bounds, hard delete,
    dedicated columns + CHECK, `company_template: {template_id, revision} | null` per CWT-B2-F2,
    all 6 JSON routes/fields/status codes/replay rules including copy replay after update/delete,
    blueprints/Agent Builder shipped-only vs procedures, and workspace UI paths/copy).
  - `docs/agent-builder-context.md:137`: adds "a company template" in the Workflows walkthrough.
  - `docs/blueprints.md`: states template bindings and Agent Builder `templates` are shipped-only
    and company-template copies are carried/bound in `procedures`; parser field tables preserved
    and verified by `blueprint_docs_fields_match_the_parser_both_ways`.
  - `company_template_e2e_tests.rs`:
    - `company_templates_end_to_end_ui_replay_runs_on_a_desk`: exercises all 6 plan steps through
      production UI handlers (`create_draft`, `save` validate, `publish`,
      `save_company_template_form`, `copy_company_template` as unit lead, `save` validate,
      `publish`, `save_binding`, `activate_binding`), `ThreadUseCases::ingest_test_email`, and
      `WorkflowEngine::spawn` over PostgreSQL + `ScriptedLlm`, with decisive assertions on HTML,
      `HX-Push-Url`, provenance (`template_origin` null, `company_template` set), intent admission,
      run state/trigger, committed `answer` output, and LLM call count.
    - `company_templates_end_to_end_json_replay_runs_on_a_desk`: exercises all 6 steps through
      production JSON handlers (`definitions::{save,validate,publish,read}`,
      `company_templates::{create,copy}` including `200 OK` keyed replays,
      `bindings::{configure,activate}`), `ThreadUseCases::ingest_test_email`, and
      `WorkflowEngine::spawn`, with decisive assertions including `company_template: {template_id, revision}`.
- **Findings:**
  - `CWT-B4-F1` (low, actionable, doc): `docs/workflow-operations.md:159-161` says "Anyone who may
    list or create workflows in the company (owners, admins, and unit managers) can view and copy
    company templates", conflating `ListManaged` (`AnyUnit`) with `CopyTemplate`
    (`DefinitionCreation`). A plain member who heads two units has `default_unit = NULL` and can
    list/view company templates but gets `404` on copy.
  - `CWT-B4-F2` (low, optional): `company_template_e2e_tests.rs:11,494` doc comments say "finish
    and reply" / "finishes and replies", while `answering_source` ends at `agent.run -> $end` with
    no `message.reply` step.
- **Evidence:**
  - Author manifest `logs/CWT-B4-R1.evidence.json` validated via `check-evidence.py` (7 PASS, 1
    NOT EXERCISED for `scripts/check.sh`, which runs after Batch 4 acceptance per plan README).
  - Freshness: latest Batch 4 edit was `22:06:35` (`company_template_e2e_tests.rs`); author logs
    `B4-gate-check-run4.txt` (`22:07:26`), `B4-author-e2e-run4.txt` (`22:09:53`), and
    `B4-author-all-cwt-run4.txt` (`22:10:12`) all postdate the last edit.
  - Reviewer independent reruns against `openbot_cwt_review` (`SQLX_OFFLINE=true`):
    - `logs/CWT-B4-R1-reviewer-e2e-and-cwt.txt`: 34 passed, 0 failed (19.32s) — covers both e2e
      replay tests, `blueprint_docs_fields_match_the_parser_both_ways`, all 30 other CWT unit/DB/
      HTTP/UI tests, and `every_workspace_write_refuses_a_cross_origin_cookie_post`.
    - `logs/CWT-B4-R1-reviewer-fmt-check.txt`: exit 0.
    - `logs/CWT-B4-R1-reviewer-diff-check.txt`: exit 0.
    - `logs/CWT-B4-R1-reviewer-transport-boundary.txt`: exit 0.
    - `logs/CWT-B4-R1-reviewer-source-modules.txt`: 8 passed, 0 failed.
  - Not exercised: `scripts/check.sh` (scheduled after Batch 4 acceptance) and live browser htmx
    swaps (handlers tested directly; CSRF/router mount covered by existing tests).
- **Outcome:** **Changes required (doc only)**, for `CWT-B4-F1`. E2E tests and the other three
  docs are accepted as is.

## CWT-B4-R2 — batch 4 correction recheck (2026-12-21)

- **Identity:** stage batch correction recheck by finding ID; reviewer B `reviewer-cwt`
  (Gemini 4 Neon High); branch `review-code`, HEAD `a87acfa4`; digest
  `f467a722b04826c0a2895fcbba0cc4a05323c5f9ad558bc8d2864bcbae7c9a13` (matched at start);
  coordination revision 2, no notices.
- **Delta verified:** `find docs src migrations -newer logs/CWT-B4-R1-reviewer-e2e-and-cwt.txt`
  confirms only `docs/workflow-operations.md` and
  `src/adapters/http/routes/workflows/ui/authoring/company_template_e2e_tests.rs` changed since
  R1 (both `22:17:22`). Read both changed ranges and `TASK.md` "Batch 4 corrections after
  CWT-B4-R1".
- **CWT-B4-F1:** closed. `docs/workflow-operations.md:159-162` now states: "Anyone who manages
  any unit in the company can view company templates (`ListManaged`), and anyone who may create
  a workflow in the company (owners, admins, and managers of their default unit, `CopyTemplate`)
  can copy one into a new draft; plain members and outsiders see none." Matches enforced code
  and `docs/workflow-language-v1.md`.
- **CWT-B4-F2:** closed, adopted. Both doc comments (`company_template_e2e_tests.rs:11` and
  `:447`) now say "finish" / "finishes" without claiming a reply step. No executable code changed.
- **Evidence:**
  - Author manifest `logs/CWT-B4-R2.evidence.json` validated via `check-evidence.py` (7 PASS, 1
    NOT EXERCISED for `scripts/check.sh`).
  - Freshness: edits at `22:17:22`; author R2 gate logs `B4-R2-gate-fmt.txt` (`22:17:35`),
    `B4-R2-gate-diff-check.txt` (`22:17:40`), and `B4-R2-gate-check.txt` (`22:18:14`, finished
    cleanly) all postdate the edits.
  - Reviewer reruns: `logs/CWT-B4-R2-reviewer-fmt-check.txt` (exit 0),
    `logs/CWT-B4-R2-reviewer-diff-check.txt` (exit 0). Unchanged executable code covered by R1
    reruns (`logs/CWT-B4-R1-reviewer-e2e-and-cwt.txt` 34/34, `transport-boundary` exit 0,
    `source_modules` 8/8).
  - Not exercised: `scripts/check.sh` (runs after Batch 4 acceptance per plan README) and live
    browser htmx swaps.
- **Outcome:** **PASS** for batch 4 at digest
  `f467a722b04826c0a2895fcbba0cc4a05323c5f9ad558bc8d2864bcbae7c9a13`. No open findings.

## CWT-FINAL-R1 — final integration / post-final-gate delta review (2026-12-22)

- **Identity:** stage final-delta review; reviewer B `reviewer-cwt` (Gemini 4 Neon High); branch
  `review-code`, HEAD `a87acfa4`; digest
  `6df015a47903838cc9875fa5306dcea7a6e673d00215fa78af860a643976fedc` (matched at start);
  coordination revision 2, no notices.
- **Delta verified:** confirmed via `git status --short` and `git diff` that only 3 files changed
  content since accepted Batch 4 digest `f467a722…9a13` (`src/lib.rs` and `src/main.rs` had empty
  diffs, only mtimes touched during `check.sh`):
  1. `src/application/workflow/templates/company.rs`: added `#[allow(clippy::manual_non_exhaustive)]`
     on `PreparedTemplateSave`, `PreparedTemplateUpdate`, `PreparedTemplateDelete`, and
     `PreparedCompanyTemplateCopy` with comment explaining why module-private `_prepared: ()`
     sealing is retained instead of crate-only `#[non_exhaustive]`. Directly addresses the 4
     Clippy `-D warnings` errors in `B4-final-check-sh-run2.txt` with zero behavior change.
  2. `assets/app.css`: rebuilt via `npm run build:css` (1 minified line updated).
  3. `plan/company-workflow-templates/README.md`: updated Status and added `## Implementation record`
     covering `CWT-B2-F2`, all 7 non-test `template_origin` reader/writer decisions from Batch 1
     step 5, and all 45 `./scripts/check.sh` gates (44 summary gates + Linux-only gate). Cross-checked
     every gate status, duration, and failure reason against `logs/B4-final-check-sh-run2.txt` and
     `logs/B4-post-final-*.txt`; no discrepancy found, and full local CI verification is explicitly
     not claimed.
- **Evidence:**
  - Author manifest `logs/CWT-FINAL-R1.evidence.json` validated via `check-evidence.py` (6 PASS,
    2 FAIL: pre-fix `check.sh` run and unrelated `cloudroom_e2e_cut_points_…` standalone rerun).
  - Freshness: `company.rs` (`00:47:52`) and `assets/app.css` (`00:47:53`) predate all post-final
    logs (`fmt` `00:48:04`, `css` `00:48:04`, `diff-check` `00:48:10`, `check` `00:48:47`,
    `clippy` `00:52:11`, `cwt-tests` `00:54:28`).
  - Reviewer independent reruns:
    - `logs/CWT-FINAL-R1-reviewer-css.txt` (`tailwindcss` + `cmp -s`): exit 0.
    - `logs/CWT-FINAL-R1-reviewer-clippy.txt` (`cargo clippy --locked --offline --all-targets -- -D warnings`): exit 0.
    - `logs/CWT-FINAL-R1-reviewer-fmt.txt`: exit 0.
    - `logs/CWT-FINAL-R1-reviewer-diff.txt`: exit 0.
    - `logs/CWT-FINAL-R1-reviewer-evidence-all.txt` (`scripts/check-workflow-evidence.py` across
      all 9 `CWT-*.evidence.json`): exit 0, 9/9 valid.
- **Outcome:** **PASS** for final integration delta at digest
  `6df015a47903838cc9875fa5306dcea7a6e673d00215fa78af860a643976fedc`. No open findings.
