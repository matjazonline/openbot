# 10B-P04 — Procedures, bindings and schedules

## Identity

- Plan `plan/10-blueprints/`, phase p04 (`04-procedures-bindings-and-schedules.md`), workflow
  implement-opus-reviewed-2_4, record root `plan/10-blueprints/phases/p04/docs/`.
- Root = author A: Opus 5.5 (`claude-opus-5-5`). Reviewer B: Fable 5.2 (reports effort low; medium unavailable,
  disclosed), agent `a3953935b8f2e5cc0` (same reviewer as p01–p03).
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `964626c3`. Starts from the
  accepted p03 artifact `c8d3fadf1952bb1266f7807551640db20bda3e57fbe1721f88bca4406c267ca5` (uncommitted working
  tree; p01–p03 files are prerequisites — the p04 batch diff is against that artifact).
- Authorizations: user "when this plan is complete, commit and start with next plan"; plan 10 decisions of 2026-11-28
  (README: proposal 2 confirmed, so agent-origin plans carry no procedure source). No commit of plan 10 without the
  user's word.
- IDs `10B-P04-…`.

## Coordination

- `plan/10-blueprints/COORDINATION.md` r7. Notices targeting p04: `10B-C001` r2 (format contract). Acknowledged; p04
  extends the v1 format additively within it (desk `bindings`, `schedules`, unit `procedures`).

## Requirements

`plan/10-blueprints/README.md`, `04-procedures-bindings-and-schedules.md` batches 04A–04C and focused checks;
AGENTS.md at root, `src/`, `src/application/`, `src/adapters/`, `src/adapters/persistence/`.

## User decisions (2026-11-29)

- Role check at plan (README decision 7), chosen over leaving it to admission.
- Ship the three role samples as catalogue templates and keep carried procedures (README decision 8). The user asked
  for both after this was explained in practice: the builder agent can then give a new unit role-based review with
  no YAML, and people still carry custom procedures.

## Status

- Gate `10B-P04-D1` r2 (r2.1–r2.9) PASS (`10B-P04-D1-R3`, TASK.md pinned at `106279e8…`). B1 accepted in phase at `14d7f041…` (`10B-P04-B1-R4`). **p04 accepted in phase** at `71a53c94…` on B's PASS `10B-P04-B2-R2` (see "p04 acceptance"). Coordination r10.

## Trace (2026-11-29): the spec against the code

The trace was an Explore agent (read-only), checked by root at the points marked ✓. These facts drive the gate.

- **C1.** `binding.outside_managed_units` does not exist. User decision U7 (plan 06 COORDINATION:29-30) keeps a
  binding outside the managed units a stranger's 404 (`management::authorize_association_on`). p04 follows U7.
- **C2 ✓.** Binding configuration refuses only a desk with no single department
  (`workflow/role_binding.rs::check_on`, `binding.role_needs_department`). Holders resolve at admission
  (`application/workflow/roles.rs::resolve_role(chain, role, need)`, a pure function, nearest holder up the chain).
  The roles a bundle uses are `bundle.compiled().role_references()` (step, role). README decision 7 adds the check at
  plan.
- **C3.** The own desk is the provisioning record's desk (10B-C001 item 2), not the desk named by slug.
- **C4.** The own desk can carry a binding that follows the lead (`follow_department_lead_on`, id in
  `workflow_provisioning_commands.result.binding_id`). Like the agent's direct binding and a room's member bindings,
  it is automatic: export does not list it and apply does not touch it.
- **C5.** `check_run_as` (`workflow/bindings.rs:219-258`): run_as must manage the binding's unit, and only the
  company owner may name someone other than the actor.
- **C6.** The editor's save sets `managing_department_id` to the creator's placement, and the column is immutable.
  Saving with a chosen unit is `save_draft_on(…, managing_department: Some(unit))`. Once a definition has an active
  binding, its authority follows the units of those bindings (learning l-cfa5b983).
- **C7.** Definition ids are unique per company: PK `(company_id, id)`. The source embeds `workflow_id`, which must
  equal the draft id (`workflow.identity`); `compiler/rebase.rs::rebase_workflow_id` rewrites it.
- **C8 ✓.** The catalogue ships `autonomous-response` and `reviewed-support` (revision 2). The role samples are
  fixtures (`application/workflow/fixtures/`).
  - `role-lead-response.yaml` and `goal-plan-approve-dispatch.yaml` use `role: lead`; the latter also has a
    `decision.human` step.
  - `department-lead.yaml` runs the agent with slug `lead` (`agent: {literal: lead}`). That is not a role, so it
    cannot be a template that works in any unit. README decision 8 ships the role-based ones (see the gate).
- **C9.** `MAX_DOCUMENT_BYTES` = `MAX_SOURCE_BYTES` = 262,144: carried sources share the document bound.
- **C10.** Schedule authority is "manages the desk's unit"
  (`schedule_management_separates_configuration_from_human_view`). The test the spec names is gone.
- **C11.** `BUILDER_STEP_TYPES` is at `application/workflow/provisioning.rs:39-47` and is enforced only by the tool's
  JSON schema, not by `AgentWorkflow::check_steps`. A blueprint enforces it itself.
- **C12.** `blueprint.ambiguous_binding` and `blueprint.procedure_source` are new codes.
- **Owners' transaction forms:**
  - Bindings: `save_binding_on(tx, &PreparedBinding)` is `pub(super)`. `PreparedBinding` is built only by
    `BindingService` or the `provisioned_*` helpers, and there is no general prepared configuration.
  - Definitions: `save_draft_on` and `publish_on` are `pub(super)`, with no authorization; the caller runs
    `authorize_target_on`.
  - Template copy: `insert_copy` opens its own transaction.
  - Schedules: every write opens its own transaction (`management::begin`); there is no `_on` form.
  - Desk responder: `provision_workflow_on`, `bootstrap_native_on`, `configure_reply_on` (all `pub(super)`).
  - Every workflow `_on` expects the company lock already held, so all are compatible with the apply prefix.

## Batches

- **B1 = 04A plus the role templates.**
  - Desk `bindings` in their three forms.
  - The two role templates shipped.
  - The plan-time role check.
  - Export, plan and apply of bindings: configure, activate and pause.
- **B2 = 04C plus 04B plus the round trip.**
  - Carried `procedures`.
  - Binding `schedules`.
  - The extended round trip and the competing procedure test.
- One gate (`10B-P04-D1`) covers the costly decisions of both batches before B1: format, identity, authority,
  transaction forms and ownership.

## Gate 10B-P04-D1 r1 (2026-11-29)

### D1.1 Format (additive to v1; 10B-C001 holds)
- `DeskSpec.bindings: Option<Vec<BindingSpec>>`, on the own desk (`unit.desk`) and on `desks` entries. Rooms take
  none (04A.7).
- A `BindingSpec` has exactly one of three forms, plus common fields.
  - Forms:
    - `responder: {agent: <agent slug>, reply: autonomous | reviewed, steps?: [CustomStep]}`
    - `template: {name: <catalogue id>, parameters?: <object>, trigger?: direct | any | mentioned | mentioned_or_reply}`
    - `procedure: {id: <uuid>, parameters?, trigger?}`
  - Common fields:
    - `active?: bool`, true for a new binding when unstated.
    - `run_as?: <person slug>`.
    - `schedules?: [ScheduleSpec]`, in B2.
- `ScheduleSpec {name, every?: <seconds ≥ 60> | at?: <RFC 3339>, timezone, enabled?: bool}`. Exactly one of `every`
  and `at`.
- `UnitSpec.procedures: Vec<ProcedureSpec {id, title, description, source}>`, in B2.
- Parse bounds:
  - `steps` ≤ `MAX_CUSTOM_STEPS`, each `type` in `BUILDER_STEP_TYPES` (C11).
  - Bindings per desk ≤ `MAX_MESSAGE_BINDINGS_PER_CHANNEL` (8).
  - Schedules per binding ≤ 32. This is new: the product has no per-binding bound, and 32 keeps the plan bounded.
  - Schedule names are unique per binding.
  - Each source ≤ `MAX_SOURCE_BYTES`; the whole document ≤ `MAX_DOCUMENT_BYTES` (C9).
  - Procedure ids are unique in the document.
- A stated `bindings` list configures the bindings it names. Bindings it does not name are left as they are. This
  narrows design 4 ("a stated list replaces") because 04A.4 forbids deleting bindings, and pausing the unnamed ones
  would act on bindings people made by hand. The same rule applies to `schedules` within a binding: none is ever
  deleted (04B.2).

### D1.2 Identity and classification of live bindings
- A desk's bindings fall into four classes, tested in this order:
  1. **Automatic: never exported, never touched.** These are:
     - the lead-following binding (C4);
     - an agent's direct binding (on a principal, not a desk);
     - a room's member bindings.
  2. **`responder`:** the binding desk provisioning made for an agent. Its provisioning record names it; the agent
     is the one its `draft` step runs (`REPLY_AGENT_STEP`).
  3. **`template`:** the definition has `template_origin`, and its template id is the key.
  4. **`procedure`:** any other definition, keyed by definition id.
- A binding's key is (desk, form, key value): the agent principal, the template id or the definition id.
- A document with two entries of one key on one desk is refused with `blueprint.ambiguous_binding`.
- When a live desk has two bindings of one key:
  - export lists that desk's bindings in `omitted` (`ambiguous_bindings {desk}`);
  - a document entry for that key is refused with `blueprint.ambiguous_binding`.

### D1.3 Plan: operations and authority
- New operations:
  - `CreateBinding {desk: ChannelRef, form, params, trigger, run_as, active}`.
  - `UpdateBinding {binding, changes}`: a new configuration revision when params, trigger or run_as change, or when
    a responder's reply or steps change.
  - `SetBindingActive {binding, active}`.
  - B2 adds `CreateSchedule`, `UpdateSchedule`, `SetScheduleEnabled`, `CreateProcedure` and `UpdateProcedure`.
    Each procedure operation saves the draft and publishes one version.
- Phases: bindings run after desks (Channel), then schedules. Procedures run before bindings (B2).
- Authority:
  - Bindings and schedules are `Unit(desk's unit)`.
  - A stated `run_as` that names a person adds `Authority::RunAs(principal)`: permitted when the viewer is the owner
    or is that person (C5). This keeps the digest independent of the viewer. `Viewer` gains the viewer's person
    principal.
  - A procedure is `Unit(the stating unit)` when new. When it exists, it is `Unit(m)` for each unit the
    definition's management role names (C6).
- The live id of a definition that is agent-owned, or managed outside the target subtree, is refused with
  `blueprint.outside_target`.
- **Role check (README decision 7):**
  - For each created or updated binding, plan takes its bundle's `role_references()`:
    - a template from the catalogue's compiled entry;
    - an existing procedure from its published bundle;
    - a carried one from its compiled source (B2).
  - It builds the desk unit's chain to the root with holders as the document leaves them: live holders, plus the
    plan's role placements, minus its removals.
  - It calls `roles::resolve_role(chain, role, need)`, where `agent.run` needs `Agent` and `decision.human` needs
    `People`.
  - A refusal is `blueprint.role_unfilled` at the binding's path, carrying the role and the `RoleRefusalKind`.
  - `PlanInputs` gains the ancestors' role holders: the target's chain plus each named unit's.
- Agent origin (proposal 2): a `procedures` entry is refused with `blueprint.procedure_source` (B2). p05 supplies
  the origin.

### D1.4 Apply: the owners, all in the apply transaction
- **Binding configure, activate and pause.**
  - A new `lifecycle::contracts::prepared_configuration(actor, current: Option<&BindingState>, bundle, params,
    run_as, trigger, escalation)` builds the `PreparedBinding`, beside the existing `provisioned_*` helpers.
  - It runs `ConfiguredBinding::new` (which validates params against the schema) and `check_message_trigger`.
  - Then comes `save_binding_on`, widened to `pub(in crate::adapters::persistence)`. It already reauthorizes and
    checks under the lock: association authority, `validate_change`, archived unit, role department, selection
    match, resource readiness, `check_run_as` and the per-desk binding cap.
  - Activation and pause go through `provisioned_activation` and then `save_binding_on`.
  - `BindingService` stays the product's path; its two checks (selectable version, readiness) are already inside
    `save_binding_on`.
- **Responder.**
  - On a new binding, the existing-desk form of `provision_workflow_on` runs (widened): a fresh definition from the
    reply mode's template with the steps, bound and selected through `bootstrap_native_on`, run_as = actor. This is
    what `create_desk_for_agent` does.
  - On a changed reply or steps: compose again, then `save_draft_on`, compile, `publish_on`, and reconfigure with
    `provisioned_reconfiguration`.
- **Template.**
  - A per-binding copy, as provisioning makes: an in-transaction form of `insert_copy`, extracted. The managing
    department is the desk's unit, and `template_origin` is recorded.
  - Then compile and `publish_on` with key `blueprint:{application}:{definition}`, then bind.
  - A stated template on a live binding of that template changes nothing unless params, trigger or run_as change.
    Template revision drift is not acted on.
- **Procedure (B2).**
  - `authorize_target_on(DefinitionCreation(id) | Definition(id))`.
  - Then `save_draft_on(…, Some(unit))` for a new one, `expected` = live revision for an existing one.
  - Then compile, then `publish_on`.
  - The id is the document's: ids are per company (C7), so the spec's minting is not needed. A carried source whose
    `workflow_id` differs from `id` is rebased (`rebase_workflow_id`) at plan, so the digest covers the stored text.
- **Schedule (B2).**
  - `create_on`, `update_on` and `set_enabled_on` are extracted from `workflow/schedules.rs`, with the same checks
    in the same order (authorize channel, active desk → `unit.archived`, room refusal, `check_binding`).
  - The product's create, update and set_enabled become `begin` + `_on`. No delete.
- Busy and deadline are unchanged (10B-C003).
- Owner refusals are `Operation` refusals, except that a compile `Diagnostic` from a carried source is a plan
  refusal (`blueprint.invalid` with the diagnostic code, message and the document path). Nothing is published from
  a document that does not plan.

### D1.5 Role templates (README decision 8)
- `TemplateCatalogue::shipped` adds `role-lead-response` and `goal-plan-approve-dispatch`, from sources moved out of
  test fixtures into `templates/`. The fixtures keep pointing at the same files.
- They are revision 1, with titles and descriptions written for the product.
- `department-lead` is not shipped. It runs an agent by slug, not by role (C8); root told the user 2026-11-29.
- Startup compile validation and `MAX_TEMPLATES` apply. The template list in the product UI grows by two.

### D1.6 Export
- Export reads each exported desk's non-automatic bindings (D1.2) with their current configuration: params,
  trigger, run_as as a person slug, and active.
- Responder steps are read from the definition's composed source, back through `AgentWorkflow`. A responder whose
  source no longer decomposes is omitted as `binding {desk, reason}`.
- Omitted:
  - ambiguous keys;
  - a `procedure` binding pinned to a version older than the definition's current published one;
  - in B2: procedures with an unpublished draft, and schedules on omitted bindings.
- B2 exports the procedures whose `managing_department_id` is in the subtree, excluding agent-owned definitions and
  template or provisioning copies, each with its current published source.

### D1.7 Failure behavior and concurrency
- Every write runs under the apply prefix and savepoint (p03).
- A product publication racing an apply that carries the same procedure is serialized by the company lock: both
  start with `management::begin` or the department prefix.
- The digest covers each procedure's live published version and content hash, so the loser is `Stale` or the
  owner's revision CAS fails (an `Operation` refusal). There are never two half-written revisions.

### D1.8 Verification plan
- **B1:**
  - `blueprint_binding_`:
    - each form through apply leaves what the product path leaves (version, params, run_as, active);
    - paused stays paused;
    - run_as defaults to the actor;
    - another person's run_as is permitted only for the owner;
    - the own desk is configured in place;
    - an ambiguous pair is refused;
    - automatic bindings are never exported or touched;
    - bound steps types are enforced.
  - `blueprint_binding_roles_`:
    - `role-lead-response` bound on a new unit's desk resolves the unit's lead at admission (scripted-model
      `Deployment` harness);
    - a chain with no lead is refused at plan;
    - a document that sets the lead in the same plan passes.
  - Catalogue tests for the two new templates.
  - Planner unit tests for D1.2 and D1.3.
  - The digest and permitted tests extended to the new operation kinds.
- **B2:**
  - `blueprint_procedure_`:
    - same compiled version as the editor's publish;
    - unchanged source plans nothing;
    - invalid source refuses whole and leaves no draft;
    - outside-target id refused;
    - agent origin refused.
  - `blueprint_procedure_competing_`.
  - `blueprint_schedule_`: create, change and pause; no delete; archived unit refused.
  - The extracted schedule owners' existing family.
  - `blueprint_roundtrip_` extended to all three forms, a schedule and a carried procedure.
- **Each batch:** fmt, clippy, the stack budget, and the owner families touched.

## Gate 10B-P04-D1 r2 — changes from r1 (2026-11-29)

### r2.1 A template binding is an unedited copy (F1)
D1.2's class 3 is narrowed. A binding counts as a `template` binding only when both hold:
- its definition has `template_origin`;
- the definition's current published source has the `SourceIdentity` the origin recorded, so the copy is unedited.

An edited copy, including the responder copies desk provisioning bakes an agent into when no provisioning record
names them, falls to class 4 and exports as a `procedure` binding by id.

The per-binding copy is a departure from 04A.1's "published for the company if it is not yet". Each template binding
gets its own definition, as desk provisioning does today, managed by the desk's unit. Each copy shows in the
company's procedure list.

### r2.2 Resources and escalation are not in v1 (F2, F3)
- The format carries neither a binding's `resources` nor its `escalation`.
- `prepared_configuration` takes both from the live state on an update, and passes empty resources and the default
  escalation on a create.
- Plan refuses with `blueprint.binding_resources` ("bind it in the product") in two cases:
  - a new binding whose bundle declares resource slots;
  - a run_as change on a binding that holds resources.

  So the run-as readiness `BindingService::configure` checks has nothing new to check in either case.
- Export lists a binding's non-empty resources as `binding_resources {desk, binding}`, and a non-default escalation
  as `binding_escalation {desk, binding}`, in `omitted`.
- Apply also runs the persistence's selectable-version predicate on the transaction. That predicate is
  `definitions.rs` `selectable_version`, which excludes native MCP broker versions. Its `_on` form is extracted.
  This keeps configure's check that `save_binding_on`'s `verify_selection` lacks.

### r2.3 Authority shape and run_as (F4)
- `Authority` gains two variants:
  - `All(Vec<Authority>)`: permitted when every part is.
  - `Definition(Uuid)`: permitted when the viewer manages a unit in that definition's live management set, read
    into `PlanInputs` from the same SQL as `workflow_definition_management_role`.
- A binding step is `Unit(desk's unit)`. When run_as is chosen and names a person, the step is
  `All([Unit(..), RunAs(p)])`.
  - "Chosen" means stated on a new binding, or stated and different from the live run_as, as in `check_run_as`.
  - A stated, unchanged run_as adds nothing.
- `RunAs(p)` is permitted when the viewer is the owner or is `p`.
- Plan also refuses a run_as person who does not manage the desk's unit (`blueprint.invalid`, at the binding's
  path). Plan reads that person's management roles for the existing units; a new unit is managed through its
  parent's chain.

### r2.4 The role check is admission's (F5)
Plan uses admission's own role requirements and calls `resolve_role` with admission's arguments. That means:
- references from the bound bundle and its child bundles;
- the need taken from `reference.mode`;
- the holder bound at `MAX_REVIEWERS + 1`.

The requirement collection in `agent_manifest/roles.rs` is extracted to a pure function if it is not one already.
Plan calls it, never a copy.

### r2.5 Schedule identity (F6)
- A schedule is identified by its name within its binding. When one binding has two live schedules with the same
  name, export omits them as `ambiguous_schedules {desk, binding}`, and a document entry with that name is refused
  with `blueprint.ambiguous_binding`.
- `at` (one-off) is the creation time, and export writes `next_run_at`. A one-off that has already run
  (`next_run_at` NULL) is omitted as `spent_schedule`.
- A schedule whose binding is company-wide (`binding_channel_id` NULL) cannot be stated in the nested format. It is
  omitted as `company_wide_schedule {desk}` and never touched.

### r2.6 Drafts, archived ids, one unit per company (F7)
- The digest covers each named live definition's draft revision, archived flag, published version id and content
  hash.
- Plan refuses with `blueprint.procedure_draft` when a live definition has an unpublished draft. That is a draft
  revision newer than the one its current version was published from. A draft saved between preview and apply
  therefore makes the plan stale, and no draft is overwritten unseen.
- An archived definition id is refused with `blueprint.conflict`: "restore or archive-free it in the editor".
- One consequence of keeping document ids: a carried procedure exists once per company. Applying it under a second
  unit is an update of the first, refused when the actor does not manage it (`Definition(id)`). Minting would have
  the same limit.

### r2.7 The narrowing of design 4 is recorded plan-wide (F8)
- README design 4 gains the note.
- Coordination notice `10B-C004` tells p05 and p06.
- Stated consequence: naming responder B on a desk where responder A is live leaves both bindings active. The
  desk's reply selection stays A, because the existing-desk provisioning path does not reselect. To replace A, the
  document states A with `active: false` alongside B.

## Gate 10B-P04-D1 r2.8 — from recheck R2 (2026-11-29)

### r2.8 A one-off in the past, and the schedule use case's checks (R2-F1)
- `PlanInputs.now` is the database clock (`now()`), read in the same read as the rest of the inputs. It is outside
  the digest.
- Plan refuses with `blueprint.invalid`, at the schedule's path, a created or changed one-off whose `at` is at or
  before `now`.
- Apply plans again under the lock with its own `now`. A one-off that becomes past between preview and apply is
  therefore refused as a whole (`Refused`), never created to fire at once.
- Export writes pending one-offs, which are in the future by definition. A spent one-off is omitted (r2.5).
- The schedule use case's `validate_write` (non-blank name, interval ≥ 60, a time for a one-off) becomes
  `pub(crate)`. Parse refuses the same shapes early, and apply calls `validate_write` itself on every create and
  update before the extracted `_on` owner. No check above an extracted owner is lost.
- The same rule holds for every extraction in p04: a use-case-level validation above an extracted owner is either
  called by apply or shown to be implied by parse, and the batch review checks this.

### r2.9 Pin (R2-F2)
The R2 pin was taken before a status edit to TASK.md, so it did not match the file. R3's inputs are pinned after
every edit to the inputs.

## B1 implementation progress

Done (compiles):
- **D1.5:**
  - `role-lead-response.yaml` and `goal-plan-approve-dispatch.yaml` moved from `workflow/fixtures/` to
    `workflow/templates/`; the fixtures `include_str!` the new path.
  - Shipped as `ROLE_LEAD_RESPONSE` / `GOAL_PLAN_APPROVE_DISPATCH`, revision 1, titled "Lead response" and "Goal
    plan, approve, dispatch".
  - Docs paths updated in `docs/workflow-language-v1.md:494` and `docs/departments.md:412`. Describing them as
    shipped templates is p06's.
  - Tests: `the_shipped_catalogue_holds_the_reply_mode_templates` (count 4) and the new
    `the_shipped_catalogue_offers_the_role_procedures_unchanged`. 48 template and catalogue tests pass.
- **D1.1 (B1 part):**
  - `DeskSpec.bindings`, `BindingSpec {responder|template|procedure, active, run_as}`, `ResponderSpec`, `ReplySpec`,
    `TemplateBindingSpec`, `ProcedureBindingSpec` and `TriggerSpec` (↔ `MessageTrigger`).
  - Parse `validate_bindings`:
    - exactly one form;
    - `MAX_CUSTOM_STEPS` and `BUILDER_STEP_TYPES`;
    - `MAX_MESSAGE_BINDINGS_PER_CHANNEL`;
    - duplicate key → `blueprint.ambiguous_binding`.
  - Export's `desk()` writes `bindings: None` until export reads them.
- **r2.4:**
  - `application/workflow/roles.rs` gains `need_of`, `RoleRequirement`, `role_requirements(compiled)` and
    `bundle_role_requirements(bundle)` (root plus frozen children, each version once).
  - Admission's `role_edges_on` now calls `need_of`; that was the only copy.
  - The catalogue stores each template's `requirements()` and `declares_resources()`.

Done (B1 complete, 2026-11-29):
- **Plan inputs** (`blueprint_bindings.rs`): desk bindings classified (D1.2, refinement 1), each with
  `superseded` (a later version of its definition is published, D1.6); chain holders; procedures with their
  latest published bundle's role requirements; run_as management (`managers`, via `membership_of` for
  owner/admin); the viewer's principal. `procedures` reads a named `ProcedureRow`.
- **Planner** (`plan/bindings.rs`): create, update and set-active; authority `Unit(desk unit)`, plus
  `RunAs(p)` when a run_as is chosen; the role check at plan (decision 7). A responder's reply change also
  restates the reply mode's parameters (`{reviewer: actor}` for reviewed, `{}` for autonomous), so apply never
  derives parameters itself.
- **Apply owners** (`workflow/provisioning_blueprint.rs`, mounted in `provisioning.rs`):
  - `provision_responder_on`: `provision_workflow_on` with `NewDesk` when the desk has no reply selection, else
    `ExistingDesk` (r2.7); writes a provisioning record `blueprint:{application}:{desk}:{agent principal}`
    shaped like desk provisioning's, so the binding reads back as a responder. The agent is published first if
    it never was (`publish_initial_on`, as a lead change does).
  - `republish_responder_on`: refuses when the definition's draft differs from the bound source; else the next
    draft (`CompanyWorkflowDraft::revised`, now shared with the lead re-point), compiled and published; the
    record's `reply_mode` follows. The caller configures the binding onto the new version.
  - `publish_template_copy_on`: `DefinitionCreation` authorized, the catalogue entry at the planned revision
    (else conflict), rebased, `insert_copy_on` (extracted from the product's `insert_copy`, managed by the
    desk's unit), compiled and published.
  - `configure_binding_on` (`selectable_version_on` → `prepared_configuration` → `save_binding_on`) and
    `set_binding_active_on` (`provisioned_activation`, with activate's selectable re-read).
  - `publish_draft_on` is the shared compile-and-publish; the lead re-point (`repoint_on`) now uses it.
- **Apply steps** (`blueprint_apply/bindings.rs`): `ChannelRef::OwnDesk` resolved from the unit's provisioning
  record; run_as resolved to the person's user (the owner's `check_run_as` enforces C5 under the lock).
- **Export**: `UnitState.bindings` (the same read as plan; `unit_state` takes the catalogue); bindings written
  per desk; omissions `ambiguous_bindings`, `binding {reason: edited_responder | unaddressed_agent |
  superseded_version}`, `binding_resources`, `binding_escalation`, `binding_run_as`. `desk()` stays
  settings-only for plan's settings comparison.
- **Schema comment**: `workflow_provisioning_commands` names the `blueprint:` key.
- **R1 corrections** below change: the record carries the responder's steps; the plan names no reviewer; the
  copy and the republish authorize as the product does.

### B1 refinements (for the batch review)

1. **Responder recovery.** `workflow_provisioning_commands` stores only the request's digest, and `AgentWorkflow`
   has no decomposition. Export and plan therefore recognise a responder by verification:
   - the binding is named by a desk provisioning record (D1.2 class 2);
   - the agent is the literal at its `draft` step;
   - `ReplyMode::{Autonomous, Reviewed}.agent_workflow().compose(AGENT_BASE_SOURCE)`, retargeted to that agent and
     rebased to the definition's id, equals the published source.

   A responder with custom steps, or an edited one, does not verify. Export omits it as `binding {desk, reason}`,
   which is D1.6's omission. A document may still state custom `steps`: apply composes them, as
   `create_desk_for_agent` does. Plan compares a stated responder by reply and steps against the live one.
   - A verified live responder has no steps, so a stated non-empty `steps` is a change.
   - A live responder that does not verify cannot be compared. A document entry for its agent is refused with
     `blueprint.conflict` ("edited in the product").

## B1 checks (2026-11-29)

Environment: toolchain 1.95.0, `DATABASE_URL=postgres://mac02@localhost:5432/openbot_p09p01_mac02` (tests use
`openbot_p09p01_mac02_test`, dropped and recreated after the init-schema comment edit), target dir
`scratchpad/target-b3`. Logs in `logs/10B-P04-B1-*.txt`.

| Check | Command | Result |
| --- | --- | --- |
| fmt | `cargo +1.95.0 fmt --all -- --check` | clean |
| clippy | `cargo +1.95.0 clippy --locked --offline --lib --tests -- -D warnings` | 10 pre-existing findings, all in files unchanged since HEAD `964626c3` (`http/attribution/mod.rs`, knowledge and run-scope test fixtures: `redundant_field_names`, `nonminimal_bool`); none in changed files (`logs/10B-P04-B1-clippy.txt`) |
| focused | `cargo test --lib -- blueprint_ templates::` | 108 passed (`logs/10B-P04-B1-tests.txt`) |
| owner families | `cargo test --lib -- blueprint_ department lead templates:: copy provision` | 536 passed, 2 failed (`logs/10B-P04-B1-focused.txt`); see below |
| stack budget | `scripts/stack-budget.sh --offline -- blueprint_` (2 MiB) | 90 passed (`logs/10B-P04-B1-stack.txt`) |

The two owner-family failures are intermittent and not on changed paths:
- `unit_resource_selection_agent_builder_skills_follow_the_placement_reach`: publication conflict in agent
  provisioning dispatch; passed 5 of 6 runs alone. Its path reaches no lead re-point, template copy or
  blueprint code, but it does reach `provision_workflow_on`, which now calls the extracted (textually identical)
  `reply_source` — corrected wording per R1-S1.
- `delegated_admin_builder_uses_actual_lead_requester_…`: a `checkpoint.model.settle` 2 s persistence bound under
  load; passed alone twice.
- A HEAD baseline was not run, so "pre-existing" is not established, only "not on the changed paths".

Verification mapping (D1.8 B1):
- Each form through apply, paused stays paused, run_as defaults to the actor, the record follows the reply:
  `blueprint_binding_each_form_applies_updates_and_replans_to_nothing` (DB). Also covers the reviewed
  responder's reviewer, the template copy managed by the desk unit, export of all three forms, the export
  re-planning to nothing, and the superseded procedure omitted after a later publication.
- Another person's run_as is the owner's only; preview's mark equals the apply outcome:
  `blueprint_binding_authorization_permitted_matches_apply` (DB; owner, admin, target lead × responder,
  procedure, run_as).
- The own desk configured in place; automatic bindings never exported or touched:
  `blueprint_binding_the_own_desk_is_configured_in_place_and_its_lead_binding_untouched` (DB).
- Ambiguous pair refused: parse `blueprint_binding_parse_enforces_one_form_builder_steps_the_cap_and_one_key`;
  live pair `blueprint_plan_binding_refuses_an_edited_responder_an_ambiguous_key_and_a_held_run_as`.
- Builder step types enforced: the same parse test.
- Chain with no lead refused at plan: `blueprint_binding_roles_a_template_needing_an_unheld_role_is_refused_at_plan`.
- A document that sets the lead in the same plan passes: the each-form test (`roles: {lead: scout}`).
- Catalogue tests: `the_shipped_catalogue_offers_the_role_procedures_unchanged` (earlier in B1).
- Planner D1.2/D1.3: `blueprint_plan_binding_a_reply_change_restates_the_reply_modes_parameters` and the refusal
  test (edited responder → conflict, held run_as change → `binding_resources`).
- Digest and permitted: `blueprint_plan_digest_follows_a_binding_steps_stated_settings`; permitted is the DB
  authorization test.
- Export omissions (pure): `blueprint_export_bindings_write_each_form_and_omit_what_the_format_cannot_state`.

Open verification gap:
- `role-lead-response` resolving the unit's lead **at admission** from a blueprint-made binding is not run.
  Admission's role resolution is covered by `role_snapshot_tests` (same `resolve_role`), and the template source
  is the role fixture's. A blueprint-made binding through the scripted-model admission harness is not.

## B1-R1 corrections (2026-11-29)

Review `10B-P04-B1-R1` requested changes. Every actionable finding is fixed in this one round.

| Finding | Disposition |
| --- | --- |
| F1 (medium) responder with steps cannot be re-planned | Fixed. The blueprint's provisioning record now carries `steps` (written by `provision_responder_on`; `republish_responder_on` updates `reply_mode` and `steps` together). `blueprint_bindings::form` recomposes with the recorded steps, so `LiveBindingForm::Responder` gains `steps`. Plan compares stated steps with them, and export writes them. Desk-provisioning records name no steps, so a product-made responder with steps still reads as edited (refinement 1 unchanged). Parse bounds a responder's steps at `MAX_RESPONDER_STEPS_BYTES` (3072), so the record stays inside its 4096-byte check. Test: `blueprint_binding_a_responder_with_steps_reads_back_and_an_edited_one_is_not_recomposed`. |
| F2 (medium) copy authorized by the creating department | Fixed. `publish_template_copy_on` authorizes `ManagementTarget::Unit(desk unit)`, the unit that manages the copy. Test: `blueprint_binding_a_template_copy_is_the_desk_units_to_make` (lead of `sub`, also placed in `other`: allowed for `sub`, refused for `other`). With the old target restored temporarily, the test failed with `NotFound("Workflow resource")`. |
| F3 (low) the digest names the acting person | Fixed. The plan states no parameters for a responder (`{}` on create; no params change on a reply change), and the planner's `responder_params` is removed. Apply derives the parameters through `reply_params_on`, extracted from `provision_binding_on` so desk provisioning and blueprints share it: on create, provisioning's own; on a reply change, the new mode's for the actor. A responder create restates the provisioned parameters when a run_as is stated. Test: the planner test asserts `changes.params == None` and that the digest is equal for two different viewers. The DB each-form test still asserts reviewer = the applying person. |
| F4 (low) republish not authorized | Fixed. `republish_responder_on` calls `authorize_target_on(Definition(workflow))` before the save and the publish, as the product path does. |
| F5 (low) claimed but not exercised | Fixed. The each-form test now asserts run_as = the applying person for all three bindings, and the procedure bound at its published version. Template-revision conflict: `blueprint_binding_a_template_copy_at_another_revision_is_a_conflict`. Republish refusal: the steps test edits the responder's definition through the product's `DefinitionService::save`, then asserts the reply change is refused at `update_binding` with "edits its desk does not run" and that the record is unchanged. The admission-time harness check is NOT EXERCISED in the R2 manifest; it runs in p04 B2, before p04 acceptance. |
| F6 (low) `update_binding` over 80 lines | Fixed. The form comparison is split into `form_changes`, which returns `None` when refused. `update_binding` keeps run_as, roles and the pushes. |
| S1 | (a) A person the same plan makes lead, refused as that unit's run_as: not changed in B1. `managers` reads live management, and the plan's own placements are not applied to run_as management. Recorded as a known limitation for B2 or p07. (b) A live responder's trigger is neither exported nor listed: not changed. The responder form states no trigger, and plan creates responders `direct`. Recorded. (c) Unindexed JSON match on provisioning records: not changed, per the persistence rule to change performance only from production evidence (company-scoped, small table). (d) Wording corrected in "B1 checks". |

### B1-R1 correction checks

| Check | Result |
| --- | --- |
| fmt | clean |
| clippy | the same 10 pre-existing findings in files unchanged since HEAD; none in changed files (`logs/10B-P04-B1-R2-clippy.txt`) |
| `blueprint_ templates::` | first run 110 passed, 1 failed (`logs/10B-P04-B1-R2-tests.txt`); rerun 111 passed (`logs/10B-P04-B1-R2-tests-rerun.txt`) |
| owner families `department lead copy provision reviewed` | 474 passed, including both tests that were intermittent in R1 (`logs/10B-P04-B1-R2-focused.txt`) |
| stack budget, 2 MiB, `blueprint_` | 93 passed (`logs/10B-P04-B1-R2-stack.txt`) |

The one failure in the first run was `blueprint_apply_timing_a_three_hundred_member_replacement_stays_inside_the_deadline` (p03's): 10.27 s against the 10 s deadline. It ran in 1.29 s and 1.25 s alone, and in 7.67 s in the parallel rerun. Member removal touches no B1 code. The test is load-sensitive under the parallel suite, and B1's added DB tests raise that load. This is flagged for the reviewer rather than adjusted.


## B1-R2 corrections (2026-11-29)

Recheck `10B-P04-B1-R2` confirmed R1 F1–F6 fixed and raised one new finding.

| Finding | Disposition |
| --- | --- |
| R2-F1 (low) the steps bound measures compact JSON; the record's check measures `jsonb` text | Fixed. `MAX_RESPONDER_STEPS_BYTES` lowered to 2048: `jsonb` text adds a byte after every `:` and `,`, at most 1.5× compact, leaving room for the record's other fields. Test `blueprint_binding_responder_steps_at_the_bound_fit_the_record` builds the densest steps at the bound (an array of `0`), asserts parse accepts them and refuses one more element, and has the database render the full record (63-character slug) and assert ≤ 4096 bytes. With the bound set back to 3072 the test fails: the record renders at 4974 bytes. |
| R2-S1 (optional) p03 timing test | Deferred to p07 as advised (serial run or smaller fixture; not a higher `APPLY_DEADLINE`). It failed again in the R3 suite run (`Deadline`) and passed alone in 9.07 s. At that time the same Postgres server was serving another project's test databases (`bizi_test_*`), with machine load average around 14, so its solo times (1.3 s earlier, 9.1 s now) track external load. |

### B1-R2 correction checks

| Check | Result |
| --- | --- |
| fmt | clean |
| clippy | the same 10 pre-existing findings in unchanged files (`logs/10B-P04-B1-R3-clippy.txt`) |
| `blueprint_ templates::` | 111 passed; 1 failed, the p03 timing test above (`logs/10B-P04-B1-R3-tests.txt`) |
| the timing test alone | passed, 9.07 s (`logs/10B-P04-B1-R3-timing-alone.txt`) |
| `blueprint_binding` | 9 passed, including the new bound test |

The owner families and the stack budget are not rerun. The change is a parse constant and a test, and neither reaches the owners or adds stack depth.

## B1-R3 corrections (2026-11-29)

| Finding | Disposition |
| --- | --- |
| R3-F1 (low) `jsonb` renders exponent numbers in full, so the compact bound is no measure | Fixed. Both writes now measure the record as the database renders it (`octet_length((record)::jsonb::text)`) and refuse it as `ProvisioningRefusal::Invalid` when over 4096, before the INSERT (`provision_responder_on`) or UPDATE (`republish_responder_on`). The apply rolls back with a refusal instead of failing the check constraint. The rule is in `provisioning_blueprint::oversized` (`MAX_RECORD_BYTES` = the check's 4096). The parse bound stays as the early check, and its comment is corrected. The bound test now adds steps holding thirteen `1e300` numbers: under the compact bound and accepted by parse, rendered by the database at over 4096 bytes, refused by `oversized`; 4096 itself is accepted. |

### B1-R3 correction checks

| Check | Result |
| --- | --- |
| fmt | clean |
| clippy | the same 10 pre-existing findings in unchanged files (`logs/10B-P04-B1-R4-clippy.txt`); the first R4 run also flagged the `oversized` re-export as unused in the library, now `#[cfg(test)]` |
| `blueprint_ templates::` | 111 passed; 1 failed, the p03 timing test again, at load average ~11 (`logs/10B-P04-B1-R4-tests.txt`, run before the re-export gating, which changes no behaviour) |
| `blueprint_binding blueprint_export_bindings blueprint_plan_binding` | 12 passed (`logs/10B-P04-B1-R4-binding-tests.txt`) |
| stack budget, 2 MiB, `blueprint_` | 94 passed, the timing test included (`logs/10B-P04-B1-R4-stack.txt`) |

## B1 acceptance (2026-11-29)

- **Accepted in phase** at artifact `14d7f041ed79ed457fdf53b5e1e1d2fc97acbd5903e4357fda644ef57199319d` (base
  `964626c3`, exclusion `plan/10-blueprints/phases/p04/docs`), on reviewer B's explicit PASS `10B-P04-B1-R4`.
- Root recomputed the digest; the four pinned inputs verify; the evidence manifest validates. Coordination is
  still r8: notice 10B-C004 targets p05 and p06, and nothing new targets p04.
- No finding remains open from R1–R4.
- Carried, not blocking B1:
  - the admission-time `role-lead-response` check (R1-F5), owed in B2 before p04 acceptance;
  - the load-sensitive p03 timing test (R2-S1), owed in p07, without raising `APPLY_DEADLINE`;
  - S1 (a) a person the same plan makes lead is refused as that unit's run_as, and (b) a responder's trigger is not
    exported. Both are known limitations.
- Review coverage, as B recorded: these were not read line by line — `document.rs`/`parse.rs` binding code,
  `plan/channels.rs`, `blueprint_apply/channels.rs`, the infra wiring, the catalogue YAML and its tests. Their
  behaviour is exercised by the DB and parse tests listed in "B1 checks".
- Status: B1 accepted in phase, not integrated; p04 is not complete. Next: B2.

## B2 implementation progress (2026-11-29)

B2 = 04C (carried procedures) + 04B (binding schedules) + the extended round trip, the competing procedure test and the
owed admission test (R1-F5). Coordination checked before the batch and before review: r8, nothing new targets p04.

- **Format** (`document.rs`, `parse.rs`, `canonical.rs`): `UnitSpec.procedures: Vec<ProcedureSpec {id, title,
  description, source}>`, sorted by id; `BindingSpec.schedules: Option<Vec<ScheduleSpec {name, every?, at?, timezone,
  enabled?}>>`, sorted by name. Parse refuses: a nil or twice-stated procedure id, an empty or over-`MAX_TITLE_BYTES`
  title, an over-`MAX_DESCRIPTION_BYTES` description, an empty or over-`MAX_SOURCE_BYTES` source, more than
  `MAX_PROCEDURES` (64); more than `MAX_BINDING_SCHEDULES` (32) schedules on a binding, a duplicate or blank name,
  `every` < 60, not exactly one of `every`/`at`, an unknown timezone. New omissions: `procedure_draft {unit,
  procedure}`, `schedules {desk, binding, count}`, `ambiguous_schedules {desk, binding}`, `spent_schedule {desk,
  binding, name}`, `company_wide_schedule {desk, count}`.
- **Operations** (`operation.rs`): `CreateProcedure {unit, id, content}`, `UpdateProcedure {procedure, revision, version,
  content_hash, changes}` (title/description/source as from/to pairs: the preview's text diff), `CreateSchedule
  {binding: BindingRef, schedule}`, `UpdateSchedule {schedule, changes {cadence, timezone}}`, `SetScheduleEnabled`.
  `BindingRef::{Existing(id), New(n)}` (the plan's nth `CreateBinding`). `ProcedureVersion::{Published(v), Carried}`
  replaces the bare version in `BindingTarget::Procedure` and `BindingChanges.version`. `Authority::Definition(id)`.
  `RefusalCode::ProcedureSource`. Phases `Procedure` (before `Binding`) and `Schedule` (after it).
- **Plan read** (`blueprint_plan.rs`, `blueprint_bindings.rs`): `PlanNames.carried`; each carried source compiled in
  the read (`carried_procedure_on`) into `PlanInputs.carried` (requirements, resources, or the diagnostic); the
  desks' schedules (`desk_schedules`, bounded by `MAX_PLAN_LIST_ROWS`); `now()` from the database (r2.8);
  `PlanProcedure.revision` and the publication's title/description/source.
- **Plan** (`plan/procedures.rs`, `plan/schedules.rs`): `carry_procedures` settles before the walk what each carried
  procedure's bindings bind (skipping archived-left units as the walk does); the walk plans each entry: agent origin →
  `procedure_source`; diagnostic → `invalid` at `…procedures[id].source` with code, message and source path;
  archived → `conflict`; agent-owned or a management unit outside the target → `outside_target`; unpublished draft →
  `procedure_draft`; equal to the publication → nothing; otherwise `UpdateProcedure` (authority `Definition(id)`);
  new → `CreateProcedure` (authority `Unit(stating unit)`). A `procedure` binding of a carried id binds
  `Carried` (or the live version when unchanged), with the compiled bundle's role requirements and resources.
  Schedules: matched by name; two live of one name → `ambiguous_binding`; a created or changed one-off at or before
  `now` → `invalid` at `….at`; enabled changes are `SetScheduleEnabled`.
- **Apply** (`blueprint_apply/procedures.rs`, `blueprint_apply/schedules.rs`): `publish_procedure_on`
  (`provisioning_blueprint.rs`): `DraftContent::check` (now `pub(crate)`), authorize (`Unit(managing)` for a new one,
  `Definition(id)` for an existing one), CAS on the planned revision, `save_draft_on`, compile, `publish_on` with key
  `blueprint:{version}`. Schedules: `ScheduleUseCases::validate_write` (now `pub(crate)`) then the extracted owner.
- **Schedule owners** (`workflow/schedules.rs`): `create_on`, `update_on`, `set_enabled_on` (and `schedule_on`) hold
  the product's checks in the product's order; `SchedulePersistence::{create, update, set_enabled}` are now
  `management::begin` + `_on` + commit. `delete` is unchanged; apply has no delete.
- **Export** (`export.rs`, `blueprint.rs`, `blueprint_bindings::unit_procedures`): the subtree units' procedures
  (not archived, not agent-owned, no `template_origin`, not named by a provisioning record, not a native broker's),
  each at its publication when it is the definition's revision, else `procedure_draft`; a written binding's schedules
  nested; the rest in `omitted`. A desk's written bindings are now sorted by key (form, then agent/template/id), so
  two companies export them in the same order (found by the round trip).

### B2 refinements (for the batch review)

1. **The carried compile is the editor's capture without HTTP/MCP selections.** `procedure_bundle_on` composes the
   production directory's layers on the transaction: step built-ins, `capture_agents_on`, the child capture, then
   `compile_bundle` with the deployment's refused kinds. `capture_agents_on` and `child_publication::capture_on` now
   take `&mut PgConnection` so the (non-locking) plan read can run them; callers are unchanged by deref coercion.
   Consequences, recorded as known limitations: (a) a source that needs an HTTP or MCP operation is refused with the
   compiler's diagnostic, since the format cannot state a selection; (b) a source can name only agents that exist
   before the apply — the read compiles before any step runs; (c) memory steps are refused, because
   `ProvisioningDeployment` refuses `UNHANDLED_STEP_KINDS` in production (stricter than the editor with memory on).
2. **A new carried procedure is authorized as `Unit(stating unit)`**, not `DefinitionCreation(id)`: the editor's
   creating-department rule names the actor's single placement, while 04C.1 makes the stating unit the manager — the
   same reasoning as B1's template copy (R1-F2).
3. **No rebase when the source already names the id**: `rebase_workflow_id` refuses an unchanged identity, so
   `stored_source` keeps a source whose `workflow_id` is the stated id and rebases otherwise.
4. **B1 defect found by the owed admission test, fixed**: `holders_after` ignored a new unit's existing-principal lead,
   which comes with `CreateUnit.lead`, not an `AssignRole` step, so a role template on such a unit's desk was refused
   `role_unfilled` at plan. The fix seeds the new unit's holders from its `CreateUnit` step.
5. **`unit.archived` from a schedule owner propagates as the error it is** (`AppError::UnitArchived`), as p03's
   `run_on` classifies owner errors; the focused test exercises the owner through the product path.
6. **The competing test accepts three outcomes**: apply wins (the editor's save then conflicts), the editor wins
   before apply plans (Stale), or the editor's draft is saved but not yet published when apply plans again
   (`procedure_draft` refusal). In every round the definition's revision is its latest version's draft revision.
7. **`document_tests` change**: `unit.procedures` was pinned as an unknown field in p01; it is now a v1 field, so the
   assertion uses `unit.workflows`.

## B2 checks (2026-11-29)

Environment: `DATABASE_URL=postgres://mac02@localhost:5432/openbot_p09p01_mac02` (tests on its `_test` sibling; the
round trip on `own_database`), toolchain 1.95.0, `--locked --offline`, target `scratchpad/target-b3`.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | clean |
| `cargo clippy --lib --tests` | the 10 pre-existing findings only, none in a B2 file |
| `cargo test --lib -- blueprint schedule` | 175 passed (`logs/10B-P04-B2-blueprint-schedule.txt`) |
| `cargo test --lib -- publication provisioning sample schedule child` (owners touched) | 600 passed, 2 ignored (`logs/10B-P04-B2-owners.txt`) |
| stack budget, 2 MiB, `blueprint_` | 105 passed (`logs/10B-P04-B2-stack-budget.txt`) |

B2-R1 artifact: base `964626c3f5a68a2c54b769016e85181c4499357f`, digest `8dbbaf898afecddfb14f052f06b79bb3a1959f1f87933d9fd7af90784d9774d9`, exclusion `plan/10-blueprints/phases/p04/docs`; manifest `logs/10B-P04-B2-R1.evidence.json` (valid: 5 PASS, 1 FAIL = pre-change baseline, 2 NOT EXERCISED with reasons); fmt and clippy logs `logs/10B-P04-B2-fmt.txt`, `logs/10B-P04-B2-clippy.txt`. Coordination r8, nothing new targets p04.

### B2 verification mapping (D1.8 B2, 04B, 04C focused checks)

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| a carried source publishes the editor's compiled version | `blueprint_procedure_a_carried_source_publishes_what_the_editor_publishes` | compiled content hash equal to the editor's publish of the same source and id in another company; stored text is the rebased source; managed by the stating unit, revision 1, one version, bound by the desk |
| unchanged source plans nothing; changed is one revision + publication | same test | re-plan 0; changed: `update_procedure, update_binding`, revision 2, version from revision 2, binding moved |
| export writes procedures with their current source | same test | export contains id and new source, re-plans to nothing |
| invalid source refuses the whole apply, no draft | `blueprint_procedure_an_invalid_source_refuses_the_whole_apply_and_leaves_no_draft` | one `invalid` refusal at `unit.procedures[id].source`; apply `Refused`; no definition, no desk |
| outside target / draft / archived / agent origin | `blueprint_procedure_outside_draft_archived_and_agent_origin_are_refused` | `outside_target`, `procedure_draft`, `conflict`, `procedure_source` (plan with `Origin::Agent` on real inputs) |
| competing publication | `blueprint_procedure_competing_a_product_publication_and_an_apply_never_half_write` | 3 rounds: two versions, latest = definition revision, exactly one winner |
| schedule create, change, pause, no delete | `blueprint_schedule_create_change_and_pause_and_none_is_deleted` | two created with stated fields; `update_schedule, set_schedule_enabled`; partial or absent list plans nothing, two remain; export carries them and re-plans to nothing |
| one-off in the past (r2.8) | same test | `invalid` at `….schedules[late].at` |
| archived unit (04B.3) | `blueprint_schedule_an_archived_units_desk_is_refused_with_unit_archived` | create and resume → `UnitArchived`; pause allowed |
| parse bounds | `blueprint_schedule_parse_refuses_the_use_cases_shapes_duplicates_and_the_bound`, `blueprint_procedure_parse_refuses_duplicate_ids_empty_titles_and_oversized_sources` | each shape refused at its path |
| `Definition` authority mark | `blueprint_procedure_permitted_follows_the_definitions_management_set` | permitted for the management set's manager only |
| round trip, all forms + schedule + carried procedure | `blueprint_roundtrip_bindings_schedules_and_a_carried_procedure_export_the_same` | export of the second company equals the first's |
| role template resolves the lead at admission (R1-F5) | `blueprint_binding_roles_a_role_template_on_a_new_units_desk_runs_its_lead_at_admission` | blueprint-made binding on a new unit's desk; email → run succeeded; `workflow_run_role_bindings` lead = the unit's lead; one model call with that agent's prompt |

Not exercised: the HTTP/MCP-selecting and memory-step carried sources (refinement 1, refused by design); the p03
timing test stays owed to p07.

## B2-R1 corrections (2026-11-29)

Review `10B-P04-B2-R1` (note `10B-P04-B2-R1-N1`) requested changes: F1, F2 (medium), F3–F5 (low), S1 (optional).
Root (= A) decided F2's design question without the user: option 1 for agents, option 2 for the rest. It meets the
spec's Outcome for the common case (a unit whose procedures run its own agents) and records the remaining
narrowing plan-wide. Coordination r9, notice `10B-C005` r1.

- **F1 fixed.** `plan/procedures.rs::disposition` compares an entry with its live publication before it looks at
  the compile. An equal entry is `Unchanged(published)` and binds with the publication's own requirements and
  resources. The compile is consulted only to create or change. Test:
  `plan::tests::procedures::blueprint_procedure_an_unchanged_entry_plans_nothing_even_when_its_compile_refuses`
  (pure). An equal entry whose compile is `Err` plans no operation and no refusal; a changed title refuses
  `invalid` at `unit.procedures[id].source`.
- **F2 fixed for agents, recorded for the rest.**
  - `capture_agents_on` takes `assumed: &BTreeSet<AgentKey>`. A key in it that the company has no agent row for
    gets a preview identity (`ASSUMED_AGENT`, non-nil, since preflight refuses nil). The editor and provisioning
    callers pass an empty set, and their behaviour is unchanged (the query now reads id and published together;
    an existing unpublished agent is still refused).
  - `PlanNames.agents` holds the document's agent slugs, and the plan read passes them as `assumed`.
  - At apply, `publish_procedure_on` calls `publish_created_agents_on` before compiling. That publishes, through
    `publish_initial_on`, each agent the source names that this apply created (`CarriedWrite.created =
    Bound.agents`), as `responder_on` does. CreateAgent runs before Procedure in phase order.
  - Test: `blueprint_procedure_a_carried_source_may_run_an_agent_the_same_document_creates` (DB). Preview has no
    refusals and apply succeeds. `scout` has a revision, and the bound version's `workflow_versions.agent_ids` is
    `[scout]` (the real id, not the preview one). The document and its export re-plan to nothing.
  - HTTP/MCP selections, memory steps and child pins from another company stay refused with the compiler's
    diagnostic. They are recorded in README decision 8 (p04 note) and notice `10B-C005` r1 (targets p05, p06,
    p07). No new refusal code: the diagnostic names the cause.
- **F3 fixed.**
  - `use_cases::schedule::{MIN,MAX}_INTERVAL_SECONDS` (60 s; 10 × 366 days) are the one bound. `validate_write`
    refuses above the maximum (product route and apply), and `parse::{MIN,MAX}_SCHEDULE_INTERVAL_SECONDS` derive
    from them.
  - Tests: `validate_write_checks_bad_inputs` (max + 1 refused, max accepted);
    `document_tests::bindings::blueprint_schedule_parse_…` (max + 1 refused at `.every`).
- **F4 fixed: degrade, not refuse.**
  - `export` writes the document with procedures when there are at most `MAX_PROCEDURES` and the result
    re-imports within its bounds. Otherwise it writes the document without them, each listed as the new
    `Omission::ProcedureLeftOut { unit, procedure }`.
  - The read no longer refuses past the bound; it stops one past it, and the variant documents that.
  - Bindings still name the procedures by id, which applies where the document was exported.
  - Test: `export_tests::blueprint_export_procedures_that_do_not_fit_are_left_out_and_the_rest_exports`. One fits
    and is written; 65 are all left out and the agents still export; three of 100 KB each (past the byte bound)
    are left out.
- **F5 fixed except `apply_step`.**
  - `disposition` was split into `disposition` and `live_disposition`, with `invalid_source` and `refused` as free
    functions.
  - `resolve_binding` → `resolve_procedure`. `export::binding` → `held_settings`. `blueprint_plan::read` →
    `named_skills`, `named_channels`. `workflows` → `carried_procedures`.
  - `document.rs` → `document/mod.rs` (846) + `document/bindings.rs` (225, the binding, schedule and procedure
    specs, re-exported).
  - `document_tests.rs` (930) + `document_bindings_tests.rs` (the binding, schedule and procedure parse tests,
    child module `bindings`).
  - `plan_tests.rs` gains no lines: the procedure tests are in `plan_procedure_tests.rs` (child `procedures`).
  - Test names moved: `document_tests::blueprint_{binding,schedule,procedure}_parse_…` →
    `document_tests::bindings::…`; `plan::tests::blueprint_procedure_permitted_…` →
    `plan::tests::procedures::…`. Same names, all still found by the `blueprint_` filter.
  - **`apply_step` kept (132 lines).** It is one exhaustive dispatch, one arm per `Operation` variant, almost every
    arm a single call. Splitting it needs a `_ => unreachable!()` arm in a second function, which loses the
    compile-time exhaustiveness the same `src/AGENTS.md` asks for.
- **S1 dispositions (optional, no change):**
  - The competing test's interleavings are not asserted: it proves "never half-written" for those that occur, as
    noted.
  - The archived-desk schedule test drives the owner, as refinement 5 says.
  - An unschedulable binding's schedule is refused at apply by the owner.
  - An overdue paused one-off fires when resumed, as in the product.
  - A preview's full sources are bounded by the document.
  - The plan read compiles without `authorize_publication_on`. Its result is a preview only, and apply authorizes
    before it publishes.

### B2-R1 correction checks (round `10B-P04-B2-R2`)

Same environment as "B2 checks". Artifact: base `964626c3`, digest `71a53c941d923cea63aed660b9e42ac8d5a7fdca47c4a4937cbbb5bdc2decaf2`, exclusion
`plan/10-blueprints/phases/p04/docs`; manifest `logs/10B-P04-B2-R2.evidence.json`.

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | clean (`logs/10B-P04-B2-R2-fmt.txt`) |
| `cargo clippy --lib --tests` | the 10 pre-existing findings only (`logs/10B-P04-B2-R2-clippy.txt`); the `result_large_err` an intermediate `live_disposition` raised is gone |
| `cargo test --lib -- blueprint schedule publication provisioning` (owners of `capture_agents_on` and the schedule bound) | 519 passed, 1 ignored (`logs/10B-P04-B2-R2-tests.txt`; built before the last `live_disposition` restructure, which the next row covers) |
| `cargo test --lib -- blueprint validate_write` after the restructure | 109 passed (`logs/10B-P04-B2-R2-blueprint.txt`) |
| stack budget, 2 MiB, `blueprint_` | 108 passed (`logs/10B-P04-B2-R2-stack-budget.txt`) |

## p04 acceptance (2026-11-29)

- **B2 and phase p04 accepted in phase** at artifact `71a53c941d923cea63aed660b9e42ac8d5a7fdca47c4a4937cbbb5bdc2decaf2` (base `964626c3`, exclusion
  `plan/10-blueprints/phases/p04/docs`), on reviewer B's explicit PASS `10B-P04-B2-R2` (note `10B-P04-B2-R2-N1`).
  B1 is accepted at `14d7f041…` (`10B-P04-B1-R4`); B2 builds on it, and the digest covers both.
- Root recomputed the digest; the four pinned inputs (`logs/10B-P04-B2-R2-inputs.sha256`) verify; the manifest
  `logs/10B-P04-B2-R2.evidence.json` validates (5 PASS, 2 NOT EXERCISED with reasons).
- Coordination r9 when the recheck was made: notices 10B-C004 r1 and 10B-C005 r1 are p04's own and target p05–p07.
  Nothing targets p04. r10 records the acceptance and registers p05.
- No finding remains open: B1-R1…R4 and B2-F1…F5 are fixed or have an accepted disposition (F5 `apply_step`); S1
  notes have dispositions. R1-F5 (admission test) is closed.
- B's non-blocking notes (no ID): an existing unpublished agent named by a carried source is still refused, with a
  message saying what to do; `publish_created_agents_on` is a safeguard since `CreateAgent` already publishes; the
  YAML-larger-than-JSON `encode` window predates B2; past 65 procedures the omission list is truncated.
- Carried to p07: the load-sensitive p03 timing test (without raising `APPLY_DEADLINE`); `plan_tests.rs` at 1,982
  lines (not grown by p04). Known limitations: S1 (a), (b) of B1; notice 10B-C005 item 3.
- Reviewer actual settings, as B reported: Fable 5.2 at low reasoning effort (medium requested, not controllable).
- Status: p04 accepted in phase, not integrated (p07 integrates). Next: p05.
