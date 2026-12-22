# Agent review findings — company-workflow-templates, phase `cwt`

Workflow `implement-opus-reviewed-2_4`. Reviewer B owns entries; append-only. Task record
`TASK.md`, review record `REVIEW.md`, notes `agent-review-notes.md` (same directory).

## CWT-B1-F1 — `ManagementTarget::Root` admits root-unit leads; G2's "Root = owners and admins" is false

- **Context:** 2026-12-21; `implement-opus-reviewed-2_4`; batch 1, architecture gate; round
  `CWT-B1-G-R1`; reviewer Opus 5.5 / xhigh (user-authorized substitution); phase `cwt`, worktree
  `/Users/mac02/orca/workspaces/openbot/review-code`; decision revision `CWT-B1-G r1`
  (`logs/CWT-B1-G-r1-decisions.md`, sha256 f5af78c4…057eb7) traced against HEAD `a87acfa4`,
  digest `a03657bf…c15`.
- **Classification:** actionable defect, **high**, category authorization / requirements.
  Originates in the gated decision (G2), inherited from the plan's D1 wording.
- **Evidence:**
  - G2: "`ManageTemplates` … mapped … to `ManagementTarget::Root` … Root management = owners and
    admins." Persistence recheck: `authorize_target_on(Root)`.
  - `ManagementTarget::Root` → `management_role_on` → `unit_management_role(actor, company, NULL)`
    (`src/adapters/persistence/administration.rs:84-95`). In the init schema
    (`migrations/20260817000000_init_schema.sql:16569-16600`) a NULL unit selects the root
    department, and for a non-owner/non-admin the `ELSE` branch returns `lead:<root>` (or
    `sponsor:<root>` for a deciding person sponsor) when the person heads the root via
    `heads_unit`. So a root-unit lead or deciding sponsor passes `Root`.
  - The codebase already relies on that distinction: `authorize_company_admin_with_locks`
    (`src/adapters/persistence/workflow/authority.rs:54-75`) exists because `Root` "excludes a
    root lead who is not an admin" only when `administers_company()` is checked;
    `delegated_administration_tests.rs:687` ("a person who leads the root manages every unit yet
    does not administer the company"); `department_unit_head_tests.rs:404` (`root_lead` →
    `Some(root)`, may create definitions).
  - Plan D1 title ("managed by owners and admins"), D3 ("Owners and admins pass both today; the
    second check keeps the rule correct if template management is ever opened to leads") and the
    batch-3 UI copy ("Saved by this company's owners and admins", "Owners and admins can save …")
    all state owner/admin only. A root lead also passes D3's second check
    (`ManageDefinition(source)`): it manages every unit, so D3's safeguard does not exclude them.
  - Impact: as decided, a root-unit lead (or deciding sponsor) can create, update and delete
    company templates, contradicting the plan's authorization statement and making the batch-3 UI
    copy promise a rule the code does not enforce (root `AGENTS.md`, "Docs and UI copy state what
    is enforced"). The verification plan (AC1.2, AC1.9) and the plan's batch-2 role matrix test a
    unit lead, which is refused by `Root` only when the unit is not the root; no planned case uses
    a root lead, so the gap would pass every planned test.
- **Required correction (decision level):** state the actual rule and enforce it at both layers.
  Either (a) owners and admins only: the service requires the `ManagementRole` returned for
  `Root` to be `Owner | Admin` (or an equivalent explicit check) and returns `NotFound`
  otherwise, and every persistence write uses an owner/admin recheck under the same locks
  (`authorize_company_admin_with_locks`, or `authorize_target_on(Root)` plus a role check), or
  (b) deliberately include root leads/sponsors and record that the plan's D1/D3 statements and
  the batch-3 copy change accordingly (a requirement change the user must agree to). Add a
  verification row with a root-unit lead (and, for (a), a deciding root sponsor) on create,
  update and delete at the service and at commit.
- **Instruction lesson:** observation — the plan and the gate equated `ManagementTarget::Root`
  with "owners and admins" without reading `unit_management_role`. Candidate guidance (scope:
  plans/gates that name a management target): "When a decision says who holds an authority,
  cite the SQL predicate that grants it and list each role it admits (owner, admin, root lead,
  deciding sponsor); `ManagementTarget::Root` admits root-unit heads." Not authorized to edit
  instructions.
- **Resolution history:**
  - 2026-12-21 (CWT-B1-G-R1): open.
  - 2026-12-21 (CWT-B1-G-R2, decision revision `CWT-B1-G r2`, `logs/CWT-B1-G-r2-decisions.md`
    sha256 5573d284…eb58; HEAD `a87acfa4`, digest `a03657bf…c15` unchanged): **substance fixed,
    residual open — downgraded to low, actionable.** G2 (r2) decides `ManageTemplates` by company
    membership (`administers_company`, owner/admin) in `LifecycleAuthorizer` after the access
    context loads, and rechecks at commit with `authority::authorize_company_admin`
    (`src/adapters/persistence/workflow/authority.rs:56-75`: company row `FOR NO KEY UPDATE`, then
    owner/admin). Verified the access context's membership is the `membership_of` role
    (`src/adapters/persistence/participant.rs:717-730`) and that `LifecycleAuthorizer` is the only
    production `WorkflowAuthorization`. AC1.16 (root lead refused on create/update/delete, may
    list/read/copy) discriminates `Root` from the membership rule. **Residual:** the r2 text still
    states the old commit-time check elsewhere: G3's preamble ("`authorize_target_on` … every
    template write … goes through it"), G3's table rows create/update/delete ("authorize Root"),
    and the Trust risk prompt ("proves Root management … at the service and again at commit").
    G3's table is the persistence protocol an implementer follows; implemented as written, the
    commit-time recheck would be `authorize_target_on(Root)`, which admits an admin demoted to
    root lead mid-write, and no planned row would catch it (the service check refuses root leads
    first). The lock claim in the preamble still holds (`authorize_company_admin` takes the same company row lock through `authorize_person_with_locks`). Fix: align those places with G2 ("authorize owner/admin
    (`authorize_company_admin`)"). Text-only; no decision change.
  - 2026-12-21 (CWT-B1-G-R3, decision revision `CWT-B1-G r3`, `logs/CWT-B1-G-r3-decisions.md` sha256 adf65e95…5809; HEAD `a87acfa4`, digest `a03657bf…c15` unchanged): **fixed (decision level); closed.** The r2→r3 diff
    shows G3's opening paragraph naming both commit-time checks (`authorize_company_admin` for
    template create/update/delete, `authorize_target_on` for a copy's `DefinitionCreation` and a
    saved version's `Definition(source)`), the create/update/delete rows naming
    `authorize_company_admin` (+ `authorize_target_on(Definition(source))` when saving a version),
    and the Trust prompt naming owner/admin membership at the service and at commit. A grep of the
    r3 section finds no remaining `Root`/`authorize_target_on` statement of the template-write
    check. The lock claim stays correct (`authorize_company_admin_with_locks` →
    `authorize_person_with_locks`).

## CWT-B1-F2 — Copy replay "exactly as `copy_template_draft`" misses a retry after the template is deleted

- **Context:** 2026-12-21; `implement-opus-reviewed-2_4`; batch 1, architecture gate; round
  `CWT-B1-G-R1`; reviewer Opus 5.5 / xhigh (user-authorized substitution); phase `cwt`, worktree
  `/Users/mac02/orca/workspaces/openbot/review-code`; decision revision `CWT-B1-G r1` traced
  against HEAD `a87acfa4`, digest `a03657bf…c15`.
- **Classification:** actionable defect, **medium**, category correctness / idempotency.
  Originates in the gated decision (G3, last paragraph; G2 service order).
- **Evidence:**
  - G3: "A copy retry is resolved at the route (batch 2), exactly as `copy_template_draft` does for
    shipped copies, but comparing the stored `company_template_id`." G2/G3 service order for copy:
    authorize `CopyTemplate` → read the template (`get`) → revision check → rebase → `insert_copy`.
  - `copy_template_draft` (`src/adapters/http/routes/workflows/definitions.rs:471-535`) attempts
    the replay lookup only in the `TemplateError::Application(AppError::Conflict(_))` arm; every
    other error is returned as is. For shipped copies that is enough because the catalogue entry
    never disappears, so a retry always reaches the insert and its key collision.
  - Company templates are hard-deleted (D10). A retry of a copy that already succeeded, sent after
    the template was deleted, fails at the service's template read with `Missing`/`NotFound`
    (G5: 404) before any identity collision, so the route never looks for the keyed draft and
    answers 404 although the draft exists with the matching `company_template_id`.
  - Required: D6 "A retry returns that draft only if its `company_template_id` matches"; D10
    "Copies keep their provenance"; `src/application/AGENTS.md` "A user submit … is idempotent per
    logical operation. A retry … must converge". The plan's batch-2 check "test … copy replays"
    does not name the deleted-template case and the gate's verification plan has no copy-replay
    row, so nothing planned would catch it. (A retry after an *update* does reach the replay,
    because the stale revision is a `Conflict`.)
- **Required correction (decision level):** make the copy replay independent of the template's
  current state. Either resolve the replay in the service right after authorization and before
  the template read (look up the keyed draft; matching `company_template_id` → return it with
  `created: false`; anything else under the key → `Conflict`), keeping the insert's key collision
  → `Conflict` → route lookup for a concurrent double submit; or have the route also treat the
  template-missing error as a possible retry. Add verification rows (service or route level):
  retry after the template is deleted → the same draft, 200; retry after the template is updated
  → the same draft, 200; the key reused for another template → 409.
- **Instruction lesson:** observation — "replay exactly as the existing path does" was copied from
  a path whose referenced object can never disappear. Candidate (scope: gates that reuse a
  replay pattern): "When reusing a replay pattern, list every error a retry can hit before the
  idempotency key is consulted, for each state the referenced object can reach (updated,
  deleted)." Not authorized to edit instructions.
- **Resolution history:**
  - 2026-12-21 (CWT-B1-G-R1): open.
  - 2026-12-21 (CWT-B1-G-R2, decision revision `CWT-B1-G r2`): **substance fixed, residual open
    — low, actionable (verification).** Replay moves into `CompanyTemplateService::copy`: after
    `CopyTemplate(workflow)` (which for an existing keyed definition already resolves through
    `workflow_definition_management_role`, `src/adapters/persistence/administration.rs:54-61`),
    `existing_draft` (over `read_draft`) runs **before** the template read; a `Company` origin
    naming the requested template is replayed, anything else is a Conflict; the check repeats when
    the insert reports a Conflict (`write_error` maps a unique violation to `conflict()`,
    `src/adapters/persistence/workflow/mod.rs:180-189`). A retry after delete or update therefore
    returns the draft (D6). AC1.19 covers retries after update and delete and a key naming another
    draft; AC1.2 counts draft reads. **Residual:** the second branch of the fix (insert Conflict →
    re-check, i.e. two concurrent submits of one copy key) has no AC row, although the Concurrency
    risk prompt lists "two retries of one copy key" as a claimant forced with `competing_writes`.
    Fix: add a row (e.g. `DefinitionEvents` barrier holds the first copy; the second, which passed
    `existing_draft` before the first committed, gets `created: false` with the same draft and no
    second row or event) or record a disposition.
  - 2026-12-21 (CWT-B1-G-R3, decision revision `CWT-B1-G r3`, `logs/CWT-B1-G-r3-decisions.md` sha256 adf65e95…5809; HEAD `a87acfa4`, digest `a03657bf…c15` unchanged): **fixed (decision level); closed.** New AC1.22: two
    submits of one copy key, `DefinitionEvents` barrier holding the first after its definition
    insert. Traced: the second's preflight and `existing_draft` see no committed draft, it waits on
    the first's company lock, then after the first commits its `DefinitionCreation` recheck
    resolves through the now-existing definition, the insert hits the primary key
    (`write_error` → Conflict) and the service re-check returns the same draft with `created:
    false`; "exactly one definition row and one `copied` event" plus `created: false` fail if the
    insert-conflict re-check is missing.

## CWT-B1-F3 — Competing-claimant and revoke tests do not force an interleaving; AC1.14's either/or assertion cannot fail

- **Context:** as CWT-B1-F2 (round `CWT-B1-G-R1`, decision revision `CWT-B1-G r1`).
- **Classification:** actionable defect, **medium**, category verification.
  Originates in the gated verification plan (AC1.9, AC1.12–AC1.14).
- **Evidence:**
  - AC1.12 "two creates at 63 … exactly one succeeds"; AC1.13 "two updates, same expected";
    AC1.14 "copy succeeds at old revision with a full draft, **or** NotFound with no draft row and
    no event"; AC1.9 "authorizer passes, membership revoked before the write". None states how the
    two claimants are made to overlap or how the revocation lands between the preflight and the
    commit.
  - Without a forced overlap, two `tokio::join!`ed writers usually serialize by timing, so a broken
    protocol (count or revision read before the company lock; template read outside the
    transaction with no in-transaction recheck) still yields one success and one conflict. AC1.14
    accepts either outcome without fixing the order, so a copy that commits after the delete has
    committed (the failure the plan names: "fails as not found") also passes.
  - The repository has the discriminating harness: `competing_writes` + `WriteBarrier` +
    `wait_until_blocked_by` (`src/adapters/persistence/managed_desk_test_support.rs:35-102`),
    which holds the first real writer after its company lock and proves the second waits on that
    backend before releasing; used by
    `delegated_admin_competing_role_removal_precedes_definition_publication`
    (`src/adapters/http/routes/workflows/delegated_definition_race_tests.rs:21`) and
    `administration_audit_competing_role_removal_and_management_write_in_both_orders`
    (`delegated_administration_tests.rs:1027`, on `own_database` because the barrier is a table
    lock). Root `AGENTS.md` requires competing-claimant tests for a concurrency protocol;
    `references/verification-contracts.md` requires stating how the assertion distinguishes the
    required outcome from the failure.
- **Required correction (verification plan):** name the mechanism per row: `own_database` +
  `competing_writes` with a new `WriteBarrier` on `workflow_templates` (creates, updates, delete)
  and the existing `DefinitionEvents` barrier where the copy is first; run copy-vs-delete in both
  orders and assert the order-specific outcome (copy first → draft with company columns and one
  `copied` event, delete then succeeds; delete first → copy `NotFound`, no draft row, no event).
  For AC1.9 use a real revocation as the first writer (as the delegated race tests do) so the
  service preflight passes and the commit-time recheck refuses, for create, update, delete and
  copy.
- **Instruction lesson:** observation — the plan and the gate named competing-claimant tests but
  not the harness. Candidate (scope: openbot gates with concurrency rows): "A competing-claimant
  row names how the overlap is forced (`competing_writes`/`WriteBarrier`) and asserts the outcome
  for each order, not an either/or." Not authorized to edit instructions.
- **Resolution history:**
  - 2026-12-21 (CWT-B1-G-R1): open.
  - 2026-12-21 (CWT-B1-G-R2, decision revision `CWT-B1-G r2`): **substance fixed, residual open
    — low, actionable (verification).** The plan now names the harness (`competing_writes` on
    `own_database`, new `WriteBarrier::WorkflowTemplates`, `DefinitionEvents` for a copy) and
    per-order assertions. Traced each row: AC1.12 holds the first INSERT (row-exclusive vs the
    barrier's SHARE) after the first's company lock, the second waits on that backend, and "exactly
    64 rows" fails for a count taken outside the lock; AC1.13 "stored title is the first's" fails
    without the `revision = expected` predicate; AC1.14 delete-first holds the DELETE, the copy's
    preflight sees the uncommitted template and the copy must then be `NotFound` with no row/event —
    fails if the in-transaction recheck is missing. AC1.9 runs demotion and write in both orders.
    **Residual:** AC1.9 lists create, update and copy; delete (a distinct production write and part
    of the original row and of this finding's fix direction) is dropped without a disposition. Fix:
    add delete to AC1.9 or record why update's case covers it. (Which barrier holds the demotion in
    the demotion-first order is an implementation detail; existing variants such as
    `DepartmentMembers`/`CompanyInvites` or a new one serve.)
  - 2026-12-21 (CWT-B1-G-R3, decision revision `CWT-B1-G r3`, `logs/CWT-B1-G-r3-decisions.md` sha256 adf65e95…5809; HEAD `a87acfa4`, digest `a03657bf…c15` unchanged): **fixed (decision level); closed.** AC1.9 now states
    its coverage: create in both orders; demotion first for update, delete and copy, each `NotFound`
    with the template row (revision, title) and definitions unchanged. The copy case's reason
    checks out: `DefinitionCreation` for a new workflow is `unit_management_role` on the actor's
    default unit (`src/adapters/persistence/administration.rs:54-61`), NULL for a member who heads
    no unit (the fixture must keep the demoted admin out of unit roles, as stated).

## CWT-B1-F4 — Verification mapping omits parts of D5, D9 and D10 that the inventories claim are proved

- **Context:** as CWT-B1-F2 (round `CWT-B1-G-R1`, decision revision `CWT-B1-G r1`).
- **Classification:** actionable defect, **low**, category verification (mapping completeness).
- **Evidence:**
  - D9 lists three behaviours for a company-template copy: listed in the Agent Builder's
    `procedures`, carried in blueprint export, bound as a procedure. AC1.11 covers
    `unit_procedures` and `available_on` only. I2 says `unedited_template` is "unchanged (DB
    tests)", but no row exercises the binding export form: `form`/`unedited_template`
    (`src/adapters/persistence/blueprint_bindings.rs:237-309`) → `LiveBindingForm::Procedure`
    (`src/application/blueprint/export.rs:661`) for a bound company copy, and still `Template`
    for an unedited shipped copy.
  - D5 "edits carry the origin unchanged" and "`workflow_versions` gets nothing new": no row saves
    a new revision of a company copy (the `save_draft_on` UPDATE at
    `src/adapters/persistence/workflow/definitions.rs:306-327` must leave the new columns), archives
    it, or publishes it and checks `workflow_versions.template_origin IS NULL` (insert at
    `definitions.rs:488-503` binds `origin_json(draft)`, which must return `None` for
    `DraftOrigin::Company`). `src/adapters/persistence/AGENTS.md` ("create, then update, then
    re-read") asks for exactly this round trip.
  - D10 "Copies keep their provenance" after delete: AC1.6 lists delete and the read model but does
    not say the copy's `company_template` is asserted after the template is deleted.
  - AC1.2 lists create/update/delete/copy/read but not `list`.
  - AC1.15 omits the plan's conditional focused check "Run the SQLx metadata gate from
    `scripts/check.sh` if any `query!` macro is added".
- **Required correction:** extend AC1.6/AC1.11 (or add rows): edit, archive and publish a company
  copy and re-read its provenance and the version's null origin; delete the template and re-read
  the copy's `company_template`; bind a company copy and assert its export form is a procedure
  while a shipped unedited copy stays a template; include `list` in AC1.2; add the conditional
  SQLx metadata gate to AC1.15.
- **Instruction lesson:** cause — inventory dispositions said "(DB tests)" without a mapped row.
  Candidate: "Every inventory disposition that cites a test names its AC row." Not authorized to
  edit instructions.
- **Resolution history:**
  - 2026-12-21 (CWT-B1-G-R1): open.
  - 2026-12-21 (CWT-B1-G-R2, decision revision `CWT-B1-G r2`): **fixed (decision level).**
    AC1.17 (edit/publish/archive keep `company_template`; published version's `template_origin`
    NULL), AC1.18 (copy provenance after the template is deleted), AC1.20 (bound company copy
    exports as a procedure; unedited shipped copy as `template:`), `list` in AC1.2, conditional
    SQLx gate in AC1.15. Execution remains for the batch review.

## CWT-B1-F5 — Templates outlive the rows they name; G1's rationale is wrong and the summary's "source workflow" has no stated source

- **Context:** as CWT-B1-F2 (round `CWT-B1-G-R1`, decision revision `CWT-B1-G r1`).
- **Classification:** actionable defect, **low**, category data model / contract.
- **Evidence:**
  - G1: "`created_by`/`updated_by` … no foreign key … (user rows are never deleted)". Accounts are
    deleted: `DELETE FROM users WHERE id=$1` in `src/adapters/persistence/user_lifecycle.rs:122`.
    The no-FK outcome matches the plan ("follow `workflow_versions.actor_id`"), but readers must
    not inner-join `users` for these columns.
  - G4's `CompanyTemplateSummary` carries "source workflow, source version", while the table (G1 =
    plan data model) stores only `created_from_version_id` and `source_version_id`, without a
    foreign key. The source workflow must come from a join on `workflow_versions`, and a version
    can disappear: agent-owned definitions cascade with their agent
    (`workflow_definitions_owner_agent_fk … ON DELETE CASCADE`, init schema 21589-21592;
    `DELETE FROM agents` in `src/adapters/persistence/agent.rs:649`), and versions cascade with
    their definition. G4 neither refuses saving from such a version nor says what the summary
    shows then. An inner join would drop the template from the list; a strict decode would fail
    the whole list. D2 requires the template not to depend on the workflow it came from.
- **Required correction:** state where "source workflow" comes from (store an immutable
  `source_workflow_id` beside `source_version_id`, or a `LEFT JOIN` giving `Option`) and that
  list/read tolerate a missing source version and a deleted account. Correct G1's rationale.
- **Instruction lesson:** cause unknown (likely the plan's convention note was taken as a fact
  about deletions). No candidate instruction.
- **Resolution history:**
  - 2026-12-21 (CWT-B1-G-R1): open.
  - 2026-12-21 (CWT-B1-G-R2, decision revision `CWT-B1-G r2`): **fixed (decision level).** G1
    rationale corrected (accounts are deleted, `user_lifecycle.rs:122`; no reader joins `users`).
    G4: source workflow is `Option<WorkflowId>` from a `LEFT JOIN` on `workflow_versions`; list and
    read tolerate a missing source version; summary gains `created_at`.

## CWT-B1-F6 — Optional: hard delete frees the keyed id (create retry resurrects; copy check is ABA-prone)

- **Context:** as CWT-B1-F2 (round `CWT-B1-G-R1`, decision revision `CWT-B1-G r1`).
- **Classification:** optional suggestion, **low**, category correctness / idempotency.
- **Evidence:** the template id is `keyed_id("workflow.company_template", company, command_key)`
  (D6) and delete is hard (D10). G3's create replay looks for the keyed row; after a delete there
  is none, so a delayed retry of the original create re-creates the template at revision 1. And
  the copy's commit-time check compares only `revision` (G3): if a template is deleted and
  re-created under the same key from another version, an in-flight copy that read revision 1 of
  the old template commits against the new one with the old source but provenance naming the new
  revision 1.
- **Suggestion:** compare `(revision, source_version_id)` (or a source hash) in the copy's
  commit-time check, and either accept and record the create-after-delete resurrection as
  intended or reject it. Both need a client to reuse a command key after a delete, so this is
  not acceptance-blocking.
- **Instruction lesson:** none supported.
- **Resolution history:**
  - 2026-12-21 (CWT-B1-G-R1): open (optional).
  - 2026-12-21 (CWT-B1-G-R2, decision revision `CWT-B1-G r2`): **adopted for copies; closed.**
    The copy's commit-time check compares `revision` and `created_at` (the row's incarnation;
    `DEFAULT clock_timestamp()`, never updated), with AC1.21 forcing a delete-and-recreate between
    the copy's read and its commit. Create-after-delete with a reused key is accepted with a
    recorded reason (no tombstone by design). Acceptable.

## CWT-B1-F7 — The manifest's main AC evidence was produced before the last source edits

- **Context:** 2026-12-21; `implement-opus-reviewed-2_4`; batch 1, batch review; round
  `CWT-B1-R1`; reviewer Opus 5.5 / xhigh (user-authorized substitution); phase `cwt`, worktree
  `/Users/mac02/orca/workspaces/openbot/review-code`; HEAD `a87acfa4`, digest
  `18adefbc34bdd3630322d1bb56699a373cb511b36f1c34da49dadf39387120f7`.
- **Classification:** actionable defect, **low**, category verification (evidence identity).
  Records only; no code change needed.
- **Evidence:** `logs/CWT-B1-R1.evidence.json` cites `logs/B1-author-company-templates-run1.txt` as
  the PASS evidence for AC1.1–AC1.9, AC1.11–AC1.19, AC1.21, AC1.22. That log was written at
  13:09:51 and its binary held 6,284 tests (17 run + 6,267 filtered). Thirteen batch files were
  modified afterwards, at 13:10:44–47, including the production files
  `src/application/workflow/templates/company.rs` and
  `src/adapters/persistence/workflow/company_templates.rs` and both new test files (`stat`
  mtimes). The binary was rebuilt at 13:12:57 with 6,286 tests; the AC1.10/AC1.20 run and the
  regression logs (13:13–13:14) use it, but the main AC run was never repeated. The edit looks
  like a `cargo fmt` pass, but nothing in the records says so, and
  `references/verification-contracts.md` treats evidence that does not match the frozen artifact
  as a verification gap. (`check-evidence.py` validates file identity, not timing, so it passes.)
- **Mitigation already in place:** the reviewer rerun on the frozen tree
  (`logs/CWT-B1-R1-reviewer-company-templates.txt`, 19/19 PASS, binary confirmed current)
  establishes the behaviour for this digest.
- **Required correction:** add a manifest entry (or a new round manifest) whose AC evidence is a
  run of the frozen tree — a fresh author run, or the reviewer log named above — and record in
  TASK.md why the 13:10 edits happened (e.g. `cargo fmt`).
- **Instruction lesson:** observation — a formatter run after the focused tests left them
  stale. Candidate (scope: author pre-freeze pass): "Run formatters before the focused test
  run whose log becomes evidence, or rerun the tests afterwards; compare source mtimes with each
  evidence log before freezing." Not authorized to edit instructions.
- **Resolution history:**
  - 2026-12-21 (CWT-B1-R1): open.
  - 2026-12-21 (CWT-B1-R2, digest `1a9f0ba0dd319b5744431b348c61ea7fa6ff81a75e666472de665f311b9cbd7f`):
    **fixed; closed.** TASK.md records the cause (`cargo fmt --all` run first in the AC1.10/AC1.20
    command). New author run `logs/B1-R2-author-company-templates.txt` (13:32:14; 20/20 PASS;
    6,287-test binary built 13:31:57) is later than every source edit (latest 13:27:10), and
    `logs/CWT-B1-R2.evidence.json` points the AC rows at it (checker: valid, 10 PASS, 1 NOT
    EXERCISED). Reviewer rerun on the frozen tree agrees
    (`logs/CWT-B1-R2-reviewer-company-templates.txt`, 22/22). Residual observation, not blocking:
    the manifest's fmt entry still cites the 13:15 `B1-gate-fmt.txt`, which predates the 13:27
    correction edits; the reviewer ran `cargo fmt --all -- --check` on the frozen tree
    (`logs/CWT-B1-R2-reviewer-fmt-check.txt`, exit 0).

## CWT-B1-F8 — Optional: a copy whose insert finds the template deleted does not try the replay

- **Context:** as CWT-B1-F7 (round `CWT-B1-R1`, digest `18adefbc…20f7`).
- **Classification:** optional suggestion, **low**, category correctness (idempotency, narrow race).
- **Evidence:** `CompanyTemplateService::copy`
  (`src/application/workflow/templates/company.rs:479-490`) re-runs `replayed` only when
  `insert_company_template_copy` returns `Conflict`. Consider two submits of one key where the
  first commits its draft and a delete of the template commits before the second reaches its
  commit. The second passed `replayed` before the first committed, then finds no template at
  commit (`company_templates.rs:324-326`) and returns 404 although its key's draft exists (D6).
  Sequential retries are correct (AC1.19).
- **Suggestion:** also run `replayed` when the insert returns the template-missing `NotFound`
  (the actor has already passed `CopyTemplate`, so the lookup reveals nothing new), or accept
  and record the race.
- **Instruction lesson:** none supported.
- **Resolution history:**
  - 2026-12-21 (CWT-B1-R1): open (optional).
  - 2026-12-21 (CWT-B1-R2, digest `1a9f0ba0…cbd7f`): **adopted; closed.**
    `insert_company_template_copy` (`src/adapters/persistence/workflow/company_templates.rs`) now
    checks, under the company lock and after the `DefinitionCreation` recheck, whether a
    definition already holds the key, and returns `Conflict` before the template read; the
    service's existing Conflict branch then runs `replayed`. The check comes after authorization,
    so it reveals nothing to an actor who does not manage the keyed draft; an unrelated or
    broker-owned draft at the key still ends in a 409; the primary key remains the backstop.
    New test `company_templates_copy_retry_racing_a_delete_returns_the_draft` makes the first
    submit commit and the template's delete commit between the retry's reads and its commit, and
    asserts `created: false` with one draft row and one event; without the new check the retry
    would get `NotFound` and the `.unwrap()` would fail. Reviewer rerun: PASS.

## CWT-B2-F1 — Batch 2: the update route's foreign-tenant probe fails on the version, never reaching the template id

> ID note: batch-2 findings take the round's batch prefix (`CWT-B2-F…`), per the workflow's
> plan/phase/task-prefixed convention (`…-B1-R1` / `…-B1-F1`).

- **Context:** 2026-12-21; `implement-opus-reviewed-2_4`; batch 2 (JSON API), batch review; round
  `CWT-B2-R1`; reviewer Opus 5.5 / xhigh (user-authorized substitution); phase `cwt`, worktree
  `/Users/mac02/orca/workspaces/openbot/review-code`; HEAD `a87acfa4`, digest
  `7c4dc9898a40cc853b7cb199d7a27bb823f4b0cd82aaa0a2dfcf775b958daf06`.
- **Classification:** actionable defect, **low**, category verification (tenancy).
- **Evidence:** the `company_templates.update` probe in `tenancy_tests.rs` sends
  `{"expected_revision": 1, …, "version_id": ids.version}` with both ids from the other company.
  `CompanyTemplateService::update` authorizes, then `saved_version` looks up the version under the
  caller's company (`published_version_content`), finds nothing, and returns `NotFound("Workflow
  version not found")` (`company.rs:371-374, 528-532`). The 404 the test asserts therefore comes
  from the foreign *version*; the foreign *template id* on the update path
  (`update_company_template`'s `WHERE company_id = $1 AND id = $2` and `unmatched_on`) is never
  reached. The later check that the other company's template is still at revision 1 would also
  hold if the update were refused for any other reason. `src/adapters/http/AGENTS.md`: "Tests must
  attempt a valid id belonging to another tenant for every new detail, nested, download, and
  mutation route." The code is correctly scoped by inspection; the test does not prove it, and
  no batch 1 test does either (`company_templates_tests.rs` and `company_tests.rs` use one company).
  (Read, delete and copy probes do reach the template id; create's only id is the version.)
- **Required correction:** probe update with the foreign template id and `version_id: null` (the
  metadata edit path, which goes straight to the scoped `UPDATE`), and keep the version probe as
  a second case or rely on create's.
- **Instruction lesson:** candidate (scope: tenancy probes): "A probe carrying more than one
  foreign id isolates each id in its own request, so the decisive refusal names the id under
  test." Not authorized to edit instructions.
- **Resolution history:**
  - 2026-12-21 (CWT-B2-R1): open.
  - 2026-12-21 (CWT-B2-R2, digest `6b219e7d…19706`): **closed.** The probe now sends
    `version_id: null`. Traced for the owner on the other company's template id: `ManageTemplates`
    passes, `content.check()` passes (a failure would be 422, and the test demands exactly 404),
    no version is looked up, `authorize_company_admin` passes, the company-scoped `UPDATE` matches
    no row, and `unmatched_on` (scoped) returns `missing_company_template` → 404. The scoped
    template lookup is the only remaining 404 source, and a scoping bug would answer 200 and fail
    the test. Reviewer rerun `logs/CWT-B2-R2-reviewer-routes-tenancy.txt` 6/6.

## CWT-B2-F2 — Optional (batch 2): the definition summary names the template `template_id`, the plan says `{id, revision}`

- **Context:** as CWT-B2-F1 (round `CWT-B2-R1`, digest `7c4dc989…daf06`).
- **Classification:** optional suggestion, **low**, category requirements / API shape.
- **Evidence:** plan batch 1 step 5: "the definition summary gains `company_template: {id,
  revision} | null`". `definitions.rs` `summary_json` emits `{"template_id": …, "revision": …}`
  (consistent with the template routes' own `template_id` key). No consumer reads it yet.
- **Suggestion:** keep `template_id` (consistent within the API) and make batch 4's docs name it,
  or rename to `id` to match the plan text. Either way record the choice.
- **Instruction lesson:** none supported.
- **Resolution history:**
  - 2026-12-21 (CWT-B2-R1): open (optional).
  - 2026-12-21 (CWT-B2-R2): **closed, declined with reason** — `template_id` kept for
    consistency with the template routes; batch 4 docs will name it (TASK.md "Batch 2 corrections
    after CWT-B2-R1"). Accepted.

## CWT-B3-F1 — Batch 3: no new workspace route is probed with another tenant's template or version id

- **Context:** 2026-12-21; `implement-opus-reviewed-2_4`; batch 3 (UI), batch review; round
  `CWT-B3-R1`; reviewer Opus 5.5 / xhigh (user-authorized substitution); phase `cwt`, worktree
  `/Users/mac02/orca/workspaces/openbot/review-code`; HEAD `a87acfa4`, digest
  `ab05bb8e2c8e79bcf6d839473b23e795618a3f29d46ed18503ef67b92e5e8f18`.
- **Classification:** actionable defect, **low**, category verification (tenancy).
- **Evidence:** `src/adapters/http/AGENTS.md`: "Tests must attempt a valid id belonging to another
  tenant for every new detail, nested, download, and mutation route." Batch 3 adds five workspace
  routes that take a caller-supplied id: POST `/ui/workflows/company-templates/{template_id}/update`,
  `…/delete`, `…/copy` (template id), POST `/ui/workflows/company-templates` (`version_id`, and the
  replace target's template id) and GET `/ui/workflows/company-templates/form` (`version_id`, a
  detail read of the version's title and description). `company_template_tests.rs` uses one
  company only (no `f.other` / `f.stranger`), and the workspace's existing foreign-tenant test,
  `access_tests.rs::an_admin_of_another_company_reaches_no_write_or_version_of_this_one`, was not
  extended. These handlers resolve the company themselves (`ui.unit_company(query.company_id)`),
  so batch 2's JSON tenancy probe does not cover them. By inspection the service scopes each id
  to the company (`published_version_content`, `update/delete/copy` `WHERE company_id`), so this
  is a missing proof, not an observed leak.
- **Required correction:** extend the foreign-tenant test (or add one beside it). The other
  company's owner (`f.stranger` on `company_id = f.other`, so `ManageTemplates` passes and the
  id decides, as in CWT-B2-F1) should try this company's template id on update, delete and copy,
  this company's version id on the form GET and on a `target=new` save, and this company's
  template id as a `target=<id>@<rev>` replace with their own version. Expect not found:
  re-renders that say "not found" for the posts, `NotFound` for the GET. Afterwards this company's
  template must be unchanged and no template or draft must exist in the other company.
- **Instruction lesson:** none new (CWT-B2-F1's candidate covers isolating ids; this one is the
  rule as written).
- **Resolution history:**
  - 2026-12-21 (CWT-B3-R1): open.
  - 2026-12-21 (CWT-B3-R2, digest `11a2f6c3…94d6`): **closed.** New test
    `company_templates_ui_foreign_ids_reach_nothing`. The other company's owner works under
    `f.other`, so `unit_company`, `ManageTemplates` and (for the replace) `ManageDefinition` of
    their own version all pass, and each request is decided by the foreign id alone:
    - update and delete on our template id (scoped `UPDATE`/`DELETE` → not found);
    - copy (scoped template read → not found);
    - `target=new` save with our version (`published_version_content` → not found);
    - replace of our template with their own published version (only the template id foreign);
    - form GET for our version (`NotFound`).
    A scoping regression would show as a success message, our template above revision 1, or a
    template or extra draft in the other company, all asserted. The posts assert the refusal
    prefix rather than the not-found text, which is enough given the roles. Placed beside the
    batch 3 tests instead of `access_tests.rs`, as the finding allowed. Reviewer rerun
    `logs/CWT-B3-R2-reviewer-ui-company-templates.txt` 11/11.

## CWT-B3-F2 — Optional (batch 3): the hostile-markup test does not reach the "saved from" title or the description sinks

- **Context:** as CWT-B3-F1 (round `CWT-B3-R1`, digest `ab05bb8e…e8f18`).
- **Classification:** optional suggestion, **low**, category verification (escaping).
- **Evidence:** `company_templates_ui_escape_hostile_titles` makes the template title hostile, but
  `saved_template` publishes the source version as "Report" with description "Shared". The new
  sinks `saved_from` (the source version's title, `pages/workflow_authoring/company_templates.rs:27-40`),
  the row description and the edit form's `<textarea>` description are not given hostile input.
  All of them call `escape_html_text` (checked by reading the code), so this is a coverage gap only.
- **Suggestion:** publish the source version with a hostile title and description in that test,
  and assert the pane and the save form carry only the escaped form.
- **Instruction lesson:** none supported.
- **Resolution history:**
  - 2026-12-21 (CWT-B3-R1): open (optional).
  - 2026-12-21 (CWT-B3-R2): **closed, adopted.** The hostile test publishes the source under a
    hostile title and saves a hostile description. It asserts the escaped heading, row
    description, "saved from <title>" text and edit-form textarea, and the absence of raw markup in
    the save re-render, the pane, the copy's header and the prefilled form.

## CWT-B4-F1 — Batch 4: `docs/workflow-operations.md` overstates who can copy company templates

- **Context:** 2026-12-21; `implement-neon-reviewed-2-4`; batch 4 (docs, end-to-end replay), batch
  review; round `CWT-B4-R1`; reviewer `reviewer-cwt` (Opus 5.5 High → switched mid-turn to Gemini
  4 Neon High); phase `cwt`, worktree `/Users/mac02/orca/workspaces/openbot/review-code`; HEAD
  `a87acfa4`, digest `2ac2916f4252f0ef843d35c88b5d18ff561d2af69c81f58d79ad0bd82063d7a2`.
- **Classification:** actionable defect, **low**, category docs/accuracy ("Docs and UI copy state
  what is enforced").
- **Evidence:** `docs/workflow-operations.md:159-161` states:
  > Anyone who may list or create workflows in the company (owners, admins, and unit managers) can
  > view and copy company templates; plain members and outsiders see none.

  In code, viewing and copying use two distinct authorization targets (`src/application/workflow/authorization.rs:128-134`, `src/adapters/persistence/administration.rs:54-79`, `migrations/20260817000000_init_schema.sql:16646-16662,16894-16930`):
  - **View (list/read):** `WorkflowOperation::ListManaged` → `ManagementTarget::AnyUnit` (`any_unit_management_role`), which admits owners, admins, and anyone who manages any unit.
  - **Copy:** `WorkflowOperation::CopyTemplate` → `ManagementTarget::DefinitionCreation`, which requires `default_unit(actor, company) IS NOT NULL` and unit management of that default unit. A plain member who leads two units has `default_unit = NULL` (verified by `default_unit_shared_matrix_across_knowledge_resources_and_workflows`, `src/adapters/persistence/department_unit_head_tests.rs:375-410`), so they can list/view company templates but are refused (`404`) when copying one.

  `docs/workflow-language-v1.md` states this split accurately (`ListManaged` vs `CopyTemplate` /
  `DefinitionCreation`), whereas `docs/workflow-operations.md` conflates the two ("list or create …
  can view and copy").
- **Required correction:** separate view and copy in `docs/workflow-operations.md` so the sentence
  matches what is enforced — e.g., anyone who may list workflows (owners, admins, and any unit
  manager) can view company templates, and anyone who may create workflows (owners, admins, and
  managers of their default unit) can copy them; plain members and outsiders see none.
- **Instruction lesson:** none new (existing `AGENTS.md` "Docs and UI copy state what is enforced"
  rule).
- **Resolution history:**
  - 2026-12-21 (CWT-B4-R1): open.
  - 2026-12-21 (CWT-B4-R2, digest `f467a722…c9a13`): **closed.** `docs/workflow-operations.md:159-162`
    now separates viewing (`ListManaged`, any unit manager) from copying (`CopyTemplate`, owners,
    admins, and managers of their default unit), matching enforced code and `docs/workflow-language-v1.md`.

## CWT-B4-F2 — Optional (batch 4): e2e test comments say "finish and reply" for a workflow with no reply step

- **Context:** as CWT-B4-F1 (round `CWT-B4-R1`, digest `2ac2916f…3d7a2`).
- **Classification:** optional suggestion, **low**, category clarity (test comments).
- **Evidence:** `src/adapters/http/routes/workflows/ui/authoring/company_template_e2e_tests.rs`
  lines 11 and 494 describe step 6 as "see the workflow run finish and reply" / "the workflow run
  finishes and replies". `answering_source` (lines 382–425) has `context` (`context.history`) →
  `answer` (`agent.run`) → `$end`, with no `message.reply` step; the test verifies the run succeeds
  and commits `answer`'s output, which already satisfies the plan's "admit a message and see the
  run finish".
- **Suggestion:** trim "and reply" / "and replies" from those two test comments so they match what
  `answering_source` executes.
- **Instruction lesson:** none supported.
- **Resolution history:**
  - 2026-12-21 (CWT-B4-R1): open (optional).
  - 2026-12-21 (CWT-B4-R2, digest `f467a722…c9a13`): **closed, adopted.** Both doc comments
    (`company_template_e2e_tests.rs:11` and `:447`) updated to "finish" / "finishes".
