# Reviewer findings — phase 10B-P04 (Procedures, bindings and schedules)

# Round `10B-P04-D1-R1` (architecture gate, decision revision r1, 2026-11-29)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) sections "User decisions", "Trace",
"Batches", "Gate 10B-P04-D1 r1" (D1.1–D1.8); batches B1 and B2; stage architecture gate; note
`10B-P04-D1-R1-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run; phase `10B-P04`;
worktree `plan08_ph1`, HEAD `964626c3`, starting artifact p03 `c8d3fadf…`; decision revision `10B-P04-D1 r1`
(TASK.md sha256 `456013ff20d32b8114e9d3454c2c2d4280d20eb9936ed98aa70f738a6faf3871`; COORDINATION.md r7); no p04 code.

## 10B-P04-D1-F1 — A template copy is classified by `template_origin` alone, so an edited copy exports as the pristine template

- **Classification:** actionable; export/plan correctness (D1.2, D1.6); severity medium.
- **Requirement:** 04A.3 (a binding is identified by what it binds), 04C.5 and README design 8 (export lists
  what the format does not say), the round-trip check.
- **Evidence:** D1.2 class 3: "the definition has `template_origin`, and its template id is the key". A template
  copy is an ordinary editable draft (`insert_copy`, `workflow/definitions.rs:100-120`; `save_draft_on` updates
  any non-archived definition), and `template_origin` is provenance only ("without treating it as template
  authority", `templates/contracts.rs:40-47`), which keeps a `source_identity`. A copy a person edited and
  published still has the origin, so it exports as `template: {name}` and a second company gets the shipped
  source, not the edited one, with nothing in `omitted`. The responder templates make it concrete: desk
  provisioning builds the definition with `CompanyWorkflowDraft::from_template` after baking the agent into the
  **source** (`provisioning_native.rs:183-209`, `retarget_agent(…, REPLY_AGENT_STEP, agent_slug)`); a binding of
  such a definition with no provisioning record (class 2 does not match) falls to class 3 and exports as
  `template: autonomous-response` with the agent lost. D1.4 also says template drift "is not acted on", so plan
  treats an edited copy as equal to a stated template.
- **Expected:** class 3 only when the definition's current published source is the catalogue template's at the
  recorded origin (the stored `source_identity` or a source comparison); otherwise it is a `procedure` (carried
  in B2, or `omitted` in B1 with a reason). A case in `blueprint_binding_` for an edited copy.
- **Resolution history:** 2026-11-29 open.

## 10B-P04-D1-F2 — A binding's `resources` and `escalation` are in neither the format nor the omissions

- **Classification:** actionable; format completeness and silent loss on update (D1.1, D1.3, D1.4, D1.6);
  severity medium.
- **Evidence:** a configuration revision stores `params`, `resources` (`BTreeMap<ResourceName,
  RuntimeResourceId>`), `run_as`, `message_trigger` and `escalation`
  (`lifecycle/contracts.rs::ConfigureBinding`; `bindings.rs::insert_configuration`). `BindingSpec` carries
  params, trigger, run_as and active. D1.4's `prepared_configuration(actor, current, bundle, params, run_as,
  trigger, escalation)` has no `resources` argument and the format has no `escalation`. `validate_change`
  treats a difference in resources as part of the configuration (`bindings.rs:139-146`), and
  `role_binding::check_on` has rules for a binding with an escalation policy. So: an `UpdateBinding` that
  rebuilds the configuration from the document drops or cannot supply the live resources (a procedure that
  declares resources then fails `ConfiguredBinding::new`/readiness, or is silently re-pointed); a live binding
  with resources or an escalation exports as if it had none; and a new binding of a procedure that needs
  resources cannot be stated at all.
- **Expected:** decide per field: carried (how a resource is named across companies), or kept from the live
  revision on update **and** listed in `omitted` on export, with a new binding of a procedure that requires
  resources refused at plan with its path. State what `prepared_configuration` takes from `current`.
- **Resolution history:** 2026-11-29 open.

## 10B-P04-D1-F3 — `save_binding_on` does not keep every check `BindingService::configure` makes

- **Classification:** actionable; a claim the gate rests on (D1.4); severity low.
- **Evidence:** configure loads the bundle through `selectable_version`
  (`workflow/definitions.rs:139-158`): the definition is not archived **and** the version is not a
  `native_mcp_brokers` version. `verify_selection` (`bindings.rs:154-176`) checks archived, stored-bundle
  equality and `supported_publication`; I found no broker exclusion in it (not traced into
  `supported_publication`). Configure also runs `configuration.check_readiness(run_as, &ResourceDirectory)`
  with the run-as's authority; persistence runs `resources::check_readiness` over the association's reach.
  The gate says both "are already inside `save_binding_on`".
- **Expected:** have the plan read resolve a `procedure`'s version by the selectable rule (one shared
  predicate), and either show the two readiness checks are the same rule or run the application one in
  `prepared_configuration`'s caller. Record what was verified.
- **Resolution history:** 2026-11-29 open.

## 10B-P04-D1-F4 — `Authority::RunAs` does not match `check_run_as`, and a step has one authority

- **Classification:** actionable; preview/apply agreement (the p03 lesson, r2.1 there); severity low.
- **Evidence:** `check_run_as` (`bindings.rs:222-258`): the run-as must manage the association
  (`authorize_association_on` as the run-as), and the owner-only rule applies when the run-as is **chosen**,
  that is new or different from the stored one, and is not the actor. D1.3 adds `RunAs(principal)` when a
  run-as is *stated*: a stated run-as equal to the live one, on a binding whose params change, is marked not
  permitted for a unit manager whom the owner function admits. The plan also does not check that the named
  person manages the desk's unit, so that surfaces as a step refusal the preview cannot show. `Step` holds one
  `authority`; "adds" needs a shape (and procedures have "`Unit(m)` for each unit").
- **Expected:** `RunAs` only when the plan creates the binding or changes its run-as to someone else; decide
  plan-time or step-time for "manages the unit" and say so; define how a step carries more than one authority
  and how `permitted` combines them; `…_permitted_matches_apply` covers the binding and procedure kinds.
- **Resolution history:** 2026-11-29 open.

## 10B-P04-D1-F5 — The plan-time role check differs from admission in three places

- **Classification:** actionable; README decision 7 against the admission rule it mirrors; severity low.
- **Evidence:** admission (`agent_manifest/roles.rs:150-200`) takes the need from
  `reference.mode` (`RoleUseMode::People` or an agent mode), not from the step type as D1.3 says; it resolves
  the references of every bundle in the run's closure, children included (`role_edges_on` per bundle), where
  D1.3 reads only the bound bundle's `role_references()`; and it reads at most `MAX_REVIEWERS + 1` holders per
  role and unit (`load_context_on`), which `resolve_role` turns into `TooMany`. The chain is the association's
  department up to the root, as D1.3 has it (`resolve_role` confirmed pure, nearest holder,
  `roles.rs:56-133`).
- **Expected:** need from `reference.mode`; include child bundles or state that their roles are left to
  admission; read holders with the same bound; a case for a sponsor role with no decider.
- **Resolution history:** 2026-11-29 open.

## 10B-P04-D1-F6 — Schedule identity and the kinds of schedule the format cannot hold are undecided

- **Classification:** actionable; 04B.1 asks for field list, identity and bounds before implementing;
  severity low.
- **Evidence:** `channel_schedules` (`init_schema.sql:3710-3733`) has no uniqueness on `name`; D1.1 makes
  names unique per binding in a document but says nothing of a live binding with two schedules of one name
  (the bindings' ambiguity rule has no schedule counterpart). A `one_off` schedule has no `at` column: its time
  is `next_run_at`, which is NULL once it has run, so a finished one-off has nothing to export, and a past `at`
  applied elsewhere either is refused or fires at once. A schedule's binding may be company-wide
  (`binding_channel_id` NULL, "p08 D1.9 allows both"), which a schedule nested under a desk's binding cannot
  express.
- **Expected:** decide and record: live duplicate names (omit and refuse, as for bindings); one-offs (not
  exported once run; a past `at` refused at plan); schedules of a company-wide binding (omitted); what
  `UpdateSchedule` may change.
- **Resolution history:** 2026-11-29 open.

## 10B-P04-D1-F7 — A carried procedure overwrites an unpublished draft the digest does not cover

- **Classification:** actionable; data loss and stale detection (D1.4, D1.7, 03E.3's rule); severity low.
- **Evidence:** D1.7: "the digest covers each procedure's live published version and content hash".
  `UpdateProcedure` runs `save_draft_on` with `expected` = the live draft revision read under the lock
  (`definitions.rs:259-287`), which replaces the draft's title, description and source. A person's unpublished
  editor draft (revision ahead of the published version) is therefore discarded by an apply whose preview never
  showed it, and a draft saved between preview and apply does not make the plan stale. D1.6 already treats an
  unpublished draft as something export omits. Also undecided: a document id that names an archived definition
  (`save_draft_on` refuses it as a conflict), and the consequence of keeping ids (C7 confirmed: PK
  `(company_id, id)`): a document with a carried procedure can be applied under one unit per company; a second
  unit gets `blueprint.outside_target`.
- **Expected:** put the live draft revision (or draft content hash) in the plan's compared state; refuse or
  show an update over a draft that differs from the published source; refuse an archived id at plan; state the
  one-unit consequence in the gate (the spec's minting has the same limit).
- **Resolution history:** 2026-11-29 open.

## 10B-P04-D1-F8 — D1.1 narrows README design 4 without recording it where later phases read it

- **Classification:** actionable; a user-adopted design changed in a phase record; severity low.
- **Evidence:** README design 4: "A list it states replaces the live list." D1.1: a stated `bindings` (and
  `schedules`) list configures what it names and leaves the rest. The reason is sound (04A.4 and 04B.2 forbid
  deletion; pausing hand-made bindings would be a surprise), and `active: false` states a pause. But README is
  unchanged, and p05 (the builder) and p06 read README and the notices. One consequence to state: a document
  that names responder B on a desk where responder A is live leaves both answering.
- **Expected:** record the exception in README's 2026-11-29 decisions (or have the user confirm it) and in a
  coordination notice; optionally have the preview list a desk's unstated active bindings, as `skipped` does
  for units.
- **Resolution history:** 2026-11-29 open.

# Round `10B-P04-D1-R2` (recheck of decision revision r2, 2026-11-29)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P04-D1 r2 — changes from
r1" (r2.1–r2.7); stage architecture-gate recheck; note `10B-P04-D1-R2-N1`; reviewer Fable 5.2
(`claude-fable-5-2`), low reasoning effort as run; phase `10B-P04`; HEAD `964626c3`; TASK.md as reviewed sha256
`b8232873e0432d3675080c27ec8c65d34602723dd186377b5bc48f2ab2f34406` (**not** the pinned
`02717829…2ecdd8`, see R2-F2); README.md and COORDINATION.md r8 match their pins; no p04 code.

## Resolution updates (appended; originals above are unchanged)

- `10B-P04-D1-F1` — 2026-11-29 recheck r2: **fixed as a decision** (r2.1: template only when the published
  source has the origin's `SourceIdentity`; edited copies are `procedure` bindings; the per-binding copy's
  departure from 04A.1 stated).
- `10B-P04-D1-F2` — 2026-11-29 recheck r2: **fixed as a decision** (r2.2: not in v1; kept from the live state on
  update; `binding_resources` / `binding_escalation` omissions; `blueprint.binding_resources` for a new binding
  with resource slots and for a run-as change on a binding holding resources).
- `10B-P04-D1-F3` — 2026-11-29 recheck r2: **fixed as a decision** (r2.2: `selectable_version` extracted to an
  `_on` form and run; the run-as readiness has nothing new to check in the two refused cases). Accepted.
- `10B-P04-D1-F4` — 2026-11-29 recheck r2: **fixed as a decision** (r2.3: `All`, `Definition(id)`, `RunAs` only
  when chosen as `check_run_as` has it, plan refusal for a run-as who does not manage the unit).
- `10B-P04-D1-F5` — 2026-11-29 recheck r2: **fixed as a decision** (r2.4: admission's own requirement
  collection, extracted and called, with `reference.mode`, child bundles and the holder bound).
- `10B-P04-D1-F6` — 2026-11-29 recheck r2: **partly fixed** (r2.5: identity by name within the binding,
  ambiguous names, spent one-offs and company-wide bindings omitted). The past one-off is still open:
  `10B-P04-D1-R2-F1`.
- `10B-P04-D1-F7` — 2026-11-29 recheck r2: **fixed as a decision** (r2.6: draft revision and archived flag in
  the digest; `blueprint.procedure_draft`; archived id refused; the one-per-company consequence stated).
- `10B-P04-D1-F8` — 2026-11-29 recheck r2: **fixed** (README design 4 note read; notice `10B-C004` r1 read; the
  responder A/B consequence stated).

## 10B-P04-D1-R2-F1 — A one-off schedule whose time has passed is created and fires

- **Classification:** actionable; remainder of `10B-P04-D1-F6`; severity low.
- **Evidence:** r2.5: "`at` (one-off) is the creation time, and export writes `next_run_at`"; only a one-off that
  has already run is omitted. Nothing refuses a stated `at` in the past. The product does not either:
  `ScheduleUseCases::validate_write` (`src/application/use_cases/schedule.rs:201-224`) requires only that a
  one-off has a time, and persistence stores `scheduled_at` as `next_run_at` (`workflow/schedules.rs:352`), which
  the due index picks up at once. An export holding a pending one-off, applied later or in another company
  after that time, therefore starts a run as a side effect of the apply, which the preview shows as an ordinary
  `CreateSchedule`. Plan is pure and has no clock, so the decision has to say where the check lives. The same
  function also holds the use case's name and interval checks, which sit above the `_on` forms D1.4 extracts.
- **Expected:** decide one: export omits pending one-offs (a point in time is not configuration); or apply
  refuses a one-off not in the future as a step refusal on the database clock; or the plan takes "now" as an
  input outside the digest and refuses. State where `validate_write`'s checks are kept for the extracted
  schedule owners (parse, or the shared function called by apply).
- **Resolution history:** 2026-11-29 open.

## 10B-P04-D1-R2-F2 — The pinned TASK.md is not the TASK.md in the worktree

- **Classification:** actionable; freshness of the reviewed input; severity low (process).
- **Evidence:** `shasum -a 256 -c logs/10B-P04-D1-R2-inputs.sha256` from the records directory: `TASK.md:
  FAILED` (pinned `0271782950616f594fab5de3ad7e444f50bc7c180da112243c176fe6b92ecdd8`, present
  `b8232873e0432d3675080c27ec8c65d34602723dd186377b5bc48f2ab2f34406`), twice, with both files carrying the same
  modification time; the other three inputs are OK. I reviewed the text present.
- **Expected:** re-pin (or restore) so the decision revision that is accepted is the one on disk.
- **Resolution history:** 2026-11-29 open.

# Round `10B-P04-D1-R3` (recheck of decision revision r2 with r2.8–r2.9, 2026-11-29)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) sections r2.8 and r2.9; stage
architecture-gate recheck; note `10B-P04-D1-R3-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), low reasoning
effort as run; phase `10B-P04`; HEAD `964626c3`; TASK.md sha256 `106279e8126a76363fb0a94d20c09bd16108039fd33d25c446029b6064f74575` (matches its pin); no p04 code.

## Resolution updates (appended; originals above are unchanged)

- `10B-P04-D1-R2-F1` — 2026-11-29 recheck r3: **fixed as a decision** (r2.8: `PlanInputs.now` from the database
  clock, outside the digest; a created or changed one-off at or before it is `blueprint.invalid`; apply re-plans
  with its own `now`; `validate_write` `pub(crate)` and called by apply before each extracted schedule owner;
  the rule generalised to every p04 extraction). This also closes the remainder of `10B-P04-D1-F6`.
- `10B-P04-D1-R2-F2` — 2026-11-29 recheck r3: **fixed** (r2.9; `shasum -c logs/10B-P04-D1-R3-inputs.sha256`
  from the records directory: 4 OK).

## 10B-P04-B1-R1-F1 — A responder applied with stated `steps` cannot be planned again

- Round `10B-P04-B1-R1`, artifact `9d43762fb8dd6b2cb3778a2f600a5f670e3bfa2c28c5ed0a0a880f9d7029fd10`. Kind:
  actionable. Severity: **medium**. Found by inspection; not run (no test states `steps`).
- Requirement: README design 4 and the phase's own D1.8 claim that applied state re-plans to nothing; gate D1.6
  ("Responder steps are read from the definition's composed source"); refinement 1 narrows D1.6 to "a responder
  with custom steps does not verify".
- Evidence:
  - `src/adapters/persistence/blueprint_bindings.rs:142-166` (`form`) recomposes with `&[]` steps only. A source
    composed with steps never equals it, so the binding reads as `EditedResponder`.
  - `src/application/blueprint/plan/bindings.rs:304-311`: a document entry for an `EditedResponder` is refused
    with `blueprint.conflict` "this responder was edited in the product; change it there".
  - `plan/bindings.rs:322-332` plans, and `blueprint_apply/bindings.rs` + `provision_responder_on` /
    `republish_responder_on` apply, a non-empty stated `steps`.
- Consequence: a document with `responder: {agent, reply, steps: [...]}` applies once. The same document, unchanged,
  is then refused whole (one refusal refuses the plan), with a message that blames a product edit nobody made. The
  only way on is to delete the entry from the document. Export omits the binding, so the round trip also loses it.
  The format accepts a field that makes its own document unusable.
- Suggested fix (either):
  1. Keep the composed steps where the responder is recognised: write `steps` into the blueprint's provisioning
     record (`provision_responder_on`, and `republish_responder_on` beside `reply_mode`), and have `form` recompose
     with the recorded steps. Plan then compares stated steps with live steps, and export writes them. A
     product-made responder with steps still has none recorded and stays `EditedResponder`.
  2. Remove `steps` from the v1 format (parse refuses it) and record the narrowing with design 4's note.
- Either way add a DB test: apply with steps, re-plan to nothing, export, re-plan the export to nothing.

## 10B-P04-B1-R1-F2 — A template binding's copy is authorized by the actor's creating department, not the desk's unit

- Kind: actionable. Severity: **medium**. Found by inspection of the SQL; not run.
- Requirement: gate r2.3 (the preview's mark equals the apply outcome; a binding step is `Unit(desk's unit)`);
  r2.1 (the copy is managed by the desk's unit).
- Evidence:
  - `src/adapters/persistence/workflow/provisioning_blueprint.rs:179-185` (`publish_template_copy_on`) calls
    `authorize_target_on(DefinitionCreation(new id))`.
  - `src/adapters/persistence/administration.rs:54-63`: for an id that does not exist this is
    `unit_management_role(actor, workflow_creating_department(actor))`.
  - `migrations/20260817000000_init_schema.sql:21301-21320`: the creating department is the actor's single
    non-root placement, else the root.
  - `plan/bindings.rs` gives a template `CreateBinding` the authority `Unit(desk unit)` only
    (`binding_authority`), and `plan::permitted` marks it from that.
- Consequence: a person placed in two or more non-root units (say lead of two units, or lead of one and member of
  another) who is not owner or admin has the root as creating department and no management role there. The
  preview marks their template binding `permitted: true`; apply fails with the owner's not-found. The copy is
  inserted as managed by the desk's unit, so the creating department is not even where it goes. Fails closed, so
  no privilege is gained; the mark is wrong and a unit lead cannot bind a shipped template on their own desk.
- `blueprint_binding_authorization_permitted_matches_apply` covers responder, procedure and run_as, not the
  template form, so it does not see this.
- Suggested fix: authorize the copy as what it is, `ManagementTarget::Unit(copy.managing)` (the same authority the
  step already carries and `save_binding_on` re-checks), and add the template form with a twice-placed lead to the
  parity test.

## 10B-P04-B1-R1-F3 — The plan digest names the acting person for a reviewed responder

- Kind: actionable. Severity: **low**. Inspection.
- Requirement: p02/p03 decision that the digest is viewer-independent (`permitted` is outside it for that
  reason); gate D1.3 kept that. Notice for p05 (agent proposes, a person applies).
- Evidence: `plan/bindings.rs:286-293` (`responder_params`) writes `{"reviewer": inputs.actor}` into
  `CreateBinding.params` and `UpdateBinding.changes.params`; `plan/mod.rs` digests the steps. `actor` is read in
  `blueprint_plan.rs:159-165` and is `None` when the actor has no person principal, which plans `{}` for a
  reviewed responder (apply then fails the parameter schema as an `Operation` refusal).
- Consequence: person X previews a document that creates or switches to a reviewed responder; person Y applying X's
  digest is always `Stale`. A person recovers by previewing again. A p05 proposal planned for an agent and applied
  by its approver can never match.
- Suggested fix: keep the reviewer out of the operation (a responder's reply mode already says "reviewed"); apply
  derives `{reviewer: applying person}` in `bindings::create`/`update`, as `provision_binding_on` does from the
  requester. If it stays, record it in COORDINATION for p05 and say it in the preview text.

## 10B-P04-B1-R1-F4 — `republish_responder_on` writes a definition without authorizing it

- Kind: actionable. Severity: **low**. Inspection.
- Requirement: gate rule that `_on` owners are unauthenticated and the caller runs `authorize_target_on`
  (C-facts of D1; r2.8's "no check above an extracted owner is lost").
- Evidence: `provisioning_blueprint.rs` `republish_responder_on` calls `save_draft_on` and `publish_draft_on` with
  no `authorize_target_on(Definition(workflow))`. The product's save and publish authorize the definition
  (`definitions.rs:162`). The only authorization on the path is the later binding save's association check.
- Consequence: normally the same people (the definition is managed through its active desk binding). They differ
  when the responder's definition is also actively bound on a desk of another unit: its management set then
  includes that unit, the product would decide by `workflow_definition_management_role`, and the blueprint decides
  by the desk alone. The write sits in the savepoint, so nothing leaks on refusal; this is an authority the owner
  path has and this one skips.
- Suggested fix: one `authorize_target_on(Definition(workflow))` at the top of `republish_responder_on`. If the
  plan should mark it, the step is `All([Unit, Definition])`, which r2.3 already provides.

## 10B-P04-B1-R1-F5 — D1.8 B1 checks that are claimed but not exercised

- Kind: actionable. Severity: **low**. Evidence review.
- Evidence:
  - `logs/10B-P04-B1-R1.evidence.json` marks the criterion "D1.8 B1 blueprint_binding_roles_" PASS with zero
    NOT EXERCISED, while TASK.md's "Open verification gap" says the admission-time resolution through the
    scripted-model harness was not run. The manifest and the text disagree.
  - "run_as defaults to the actor" is mapped to the each-form test, which never reads `run_as_user_id`.
  - "each form … leaves what the product path leaves (version, params, run_as, active)": version and run_as are
    not asserted for any form.
  - No test applies stated `steps` (F1), binds a template as a non-admin (F2), hits the template-revision
    conflict, or the `republish_responder_on` refusal for a changed draft.
  - The stack-budget run covers `blueprint_` at 2 MiB (90 passed): adequate for the new boxed steps.
- Does the open gap block acceptance? Not by itself: activation runs `role_binding::check_on` in the each-form
  test, the role source is the fixture's, and `resolve_role` is admission's. But it is a gate-promised check, so
  it must be either run or declared: mark it NOT EXERCISED in the manifest with the phase that will run it (B2 or
  p07), or add the test now. The run_as and version assertions are a few lines in the existing test.

## 10B-P04-B1-R1-F6 — `update_binding` is 100 lines

- Kind: actionable. Severity: **low**. `src/AGENTS.md:41` (a function past ~80 lines).
- Evidence: `src/application/blueprint/plan/bindings.rs:295-394`. The form comparison (lines 304-352) is a natural
  extraction (`form_changes(spec, live, resolved) -> Result<BindingChanges, ()>`). `apply_step`
  (`blueprint_apply/mod.rs`, 112 lines) is a flat dispatch and was accepted in that shape at p03; noted only.

## 10B-P04-B1-R1-S1 — optional notes

- Kind: optional.
- A person the same document makes a unit's lead cannot be that unit's `run_as` in the same plan
  (`plan/bindings.rs:222-225` reads live management only, while the role check uses `holders_after`). It matches
  r2.3's wording and fails closed; worth a sentence in p06's docs.
- A live responder's trigger and a product-set parameter are not written by export and not an omission. On the
  same company nothing changes (unstated is left alone); on another company the trigger silently becomes the
  default.
- `desk_bindings` and `republish_responder_on` match provisioning records by `result ->> 'binding_id'`, a JSON
  expression with no index; each is a scan of the company's provisioning commands. Bounded by the company, fine
  now; an expression index if it shows up.
- `procedures` runs two queries per named procedure (bundle, management set). The document bounds the count
  (≤ 8 bindings per desk, desks under the channel bound); B2 should keep the bound when procedures are carried.
- The two owner-family failures: I ran both alone three times, all passed
  (`logs/10B-P04-B1-R1-reviewer-tests.txt`). The first one's path does reach changed code: `provision_workflow_on`
  now calls the extracted `reply_source`. The extraction is textually the same composition, so I accept
  "intermittent", but "not on changed paths" is not accurate for it. No HEAD baseline exists; p07's full gate
  should record one if either fails again.

## Resolution updates, round `10B-P04-B1-R2` (appended; originals above are unchanged)

Rechecked at digest `57b6dd5ff2339c714a3a3c9c958574ef1dc6c8df4ba201492e4bbf222865b77d`.

- `10B-P04-B1-R1-F1`: **fixed**, except the size bound (see `10B-P04-B1-R2-F1`). The record carries `steps`
  (`provision_responder_on`; `republish_responder_on` merges `reply_mode` and `steps`), `form` recomposes with them,
  plan compares stated with recorded steps (`form_changes`), export writes them. The steps test applies, re-plans
  to nothing, exports and re-plans the export to nothing (reviewer run: passed).
- `10B-P04-B1-R1-F2`: **fixed**. `publish_template_copy_on` authorizes `ManagementTarget::Unit(copy.managing)`;
  the twice-placed lead test passes for the led unit and is refused for the other.
- `10B-P04-B1-R1-F3`: **fixed**. Plan states `{}` for a new responder and no params change on a reply change; apply
  derives through `reply_params_on`, which desk provisioning now calls too. A missing person principal is the
  owner's not-found, as in desk provisioning.
- `10B-P04-B1-R1-F4`: **fixed**. `authorize_target_on(Definition(workflow))` precedes the save and the publish.
- `10B-P04-B1-R1-F5`: **fixed**. run_as and the procedure's version are asserted; the revision conflict and the
  republish refusal have tests; the admission harness is NOT EXERCISED in the manifest, owed in p04 B2 before p04
  acceptance. I will check it at the B2 review.
- `10B-P04-B1-R1-F6`: **fixed**. `update_binding` is under the limit; `export.rs::binding` is now 84 lines with
  the steps arm, borderline, noted only.
- `10B-P04-B1-R1-S1`: dispositions accepted; (a) and (b) recorded as known limitations.

## 10B-P04-B1-R2-F1 — The steps bound is measured in compact JSON, the record's limit in `jsonb` text

- Round `10B-P04-B1-R2`. Kind: actionable. Severity: **low**. Inspection plus one read-only query.
- Evidence:
  - `src/application/blueprint/parse.rs:719-725` bounds `serde_json::to_vec(steps)` at
    `MAX_RESPONDER_STEPS_BYTES` = 3072, reasoning that the record is bounded at 4096 in all.
  - The constraint is `octet_length((result)::text) <= 4096`
    (`migrations/20260817000000_init_schema.sql`, `workflow_provisioning_commands_result_check`). `jsonb` text puts
    a space after every `:` and `,`.
  - Measured on the dev database: a 3,045-byte compact array of short strings (an `enum`, the shape the test's own
    `output_schema` uses) is 3,805 bytes as `jsonb` text. The record's other fields (five uuids, slug, reply mode,
    keys) add about 350 to 400.
- Consequence: a document inside the stated bound can fail the INSERT in `provision_responder_on`, or the UPDATE
  in `republish_responder_on`, on the check constraint. That is a database error inside apply (rolled back by the
  transaction), not a `blueprint.too_large` refusal at parse or preview. Needs roughly 2.9 KB of dense steps.
- Suggested fix: bound what the database measures. Either lower the compact bound so the worst expansion fits
  (expansion is at most 1.5x, so 2,048 compact leaves room), or count the separators (compact bytes plus the number
  of structural `:` and `,`). A parse test at the bound with a dense array, applied once in the DB test or checked
  against the constant, keeps it honest.

## 10B-P04-B1-R2-S1 — optional: the p03 timing test under suite load

- Kind: optional. `blueprint_apply_timing_a_three_hundred_member_replacement_stays_inside_the_deadline` took 10.27 s
  in one parallel run against the 10 s `APPLY_DEADLINE`; 1.3 s alone, and it passed in my 12-test run.
- Judgment: not a B1 regression. Member removal reaches no B1 code, and the deadline counts wall time from
  `locked_at`, so the test measures the machine under the whole suite as much as the apply. It does not block B1.
- It will recur at p07's full-suite gate. Do not raise `APPLY_DEADLINE` for it (root AGENTS.md, raised limits).
  Options for p07: assert on a margin the test measures alone (for example run it in a serial group), or shrink
  the fixture. Record whichever is chosen.

## Resolution updates, round `10B-P04-B1-R3` (appended; originals above are unchanged)

Rechecked at digest `632fda4885c1e8eac49ebc94a3681785b4ccfc65c5ca2a23f4dcb5dfa5315234`.

- `10B-P04-B1-R2-F1`: **fixed for separators, not for numbers** (see `10B-P04-B1-R3-F1`).
  `MAX_RESPONDER_STEPS_BYTES` is 2048 and the new test shows the densest separator shape at the bound renders
  inside 4096 with a 63-character slug (reviewer run: passed).
- `10B-P04-B1-R2-S1`: left for p07 as advised; the second failure under an unrelated load (average ~14) supports
  "load-sensitive", not a regression.

## 10B-P04-B1-R3-F1 — `jsonb` also expands numbers written with an exponent, so 1.5× is not the worst case

- Round `10B-P04-B1-R3`. Kind: actionable. Severity: **low**. Inspection plus one read-only query. I should have
  seen this when I wrote "expansion is at most 1.5x" in `R2-F1`; that statement of mine was wrong.
- Evidence:
  - `parse.rs:47-51` states the record's `jsonb` text is "at most 1.5 times the compact size".
  - `jsonb` stores numbers as `numeric` and renders them in full. Measured on the dev database:
    `octet_length('[1e300]'::jsonb::text)` = 303 and `'[1e-300]'` = 304, from 7 and 8 compact bytes.
  - `CustomStep.definition` is a free `Map<String, Value>` (`templates/agent_workflow.rs:43-47`), and
    `serde_json` (no `arbitrary_precision`) reads `1e300` as an `f64` and writes it back as `1e300`. The record is
    bound as that JSON (`provision_responder_on`, `republish_responder_on`).
- Consequence: thirteen such numbers in a step's literal (about 80 compact bytes) render past 4096. If the composed
  workflow compiles, the record INSERT or UPDATE fails on the check constraint: the same database error inside
  apply, rolled back, that `R2-F1` described. The shape is contrived, but the documented invariant is false and the
  test's "densest shape" is not the densest.
- Suggested fix: bound what the database measures at the write. Before the INSERT and the UPDATE, read
  `octet_length(($1::jsonb)::text)` for the record and return `ProvisioningRefusal::Invalid` ("the responder's
  steps are too large to record") when it is over 4096; keep the parse bound as the early check and correct its
  comment. One assertion with `[1e300; 13]` in the existing test covers it. Alternatively refuse, at parse, a
  number in `steps` that is not an integer or a plain decimal; the write-time check is smaller and exact.

## Resolution updates, round `10B-P04-B1-R4` (appended; originals above are unchanged)

Rechecked at digest `14d7f041ed79ed457fdf53b5e1e1d2fc97acbd5903e4357fda644ef57199319d`.

- `10B-P04-B1-R3-F1`: **fixed**. `provision_responder_on` measures `octet_length(($1::jsonb)::text)` of the record
  before the INSERT, and `republish_responder_on` measures the merged record with the same expression and WHERE
  as its UPDATE; over 4096 either returns `ProvisioningRefusal::Invalid` through `oversized`. The parse comment
  now says the write is the measure. The test shows thirteen `1e300` pass parse, render past 4096, and are
  refused by `oversized`.
- Residual, optional, no ID: the test exercises `oversized` on the measured size, not an apply that reaches the
  refusal (such steps would have to compile first). The two measuring queries are a few lines each and read
  directly; accepted.
- No open finding from rounds `10B-P04-B1-R1`…`-R4`. Carried to the B2 review: the admission harness test
  (`R1-F5`, NOT EXERCISED). Carried to p07: the load-sensitive p03 timing test (`R2-S1`).

## 10B-P04-B2-F1 — An unchanged carried procedure is compiled before it is compared, so an export can be refused at home

- Round `10B-P04-B2-R1`, artifact `8dbbaf898afecddfb14f052f06b79bb3a1959f1f87933d9fd7af90784d9774d9`. Kind:
  actionable. Severity: **medium**. Found by inspection; not run (I may not add tests).
- Requirement: spec 04C.4 ("A stated source equal to the current published source is no operation"), 04C.5
  (export writes each procedure with its current published source), README design (an export re-plans to nothing),
  spec Outcome ("an exported setup works when it is recreated").
- Evidence:
  - `src/adapters/persistence/blueprint_plan.rs:176-189` compiles every carried source in the read
    (`carried_procedure_on`), whatever the company already holds.
  - `src/application/blueprint/plan/procedures.rs:139-151` (`disposition`) returns the compile diagnostic as a
    refusal before it looks for the live definition (lines 157-162) or compares with the publication (196-203).
  - `procedure_bundle_on` (`workflow/provisioning_blueprint.rs`) selects no HTTP or MCP operation and compiles with
    the blueprint deployment's refused kinds, which are always `UNHANDLED_STEP_KINDS` (`infra/workflow.rs:349-353`),
    so memory steps are refused even where the editor accepts them (B2 refinement 1 a, c).
  - `blueprint_bindings::unit_procedures` exports every procedure the units manage, with no regard to what its
    steps need.
- Consequence: a unit that manages one procedure with an HTTP step, an MCP step, a memory step, or an agent that
  has since been removed exports a document that the same company, with nothing changed, cannot plan: the whole
  plan is refused at `unit.procedures[i].source`. The user must hand-delete the entry. The round-trip test passes
  because its procedure is a `data.map`.
- Suggested fix: compare first. When the stored source (after `stored_source`) equals the live publication's source
  and the definition has no newer draft, the entry is `Unchanged` without compiling; its requirements and resources
  come from the live published bundle that `procedures` already reads. Only a new or changed source is compiled.
  Then the limits of refinement 1 apply only where something would be published. Add a DB test: a procedure
  published through the editor with a selection (or a memory step under a memory deployment), exported, re-planned
  to nothing. Export should also say what will not travel (an omission note per such procedure), since another
  company will refuse it.

## 10B-P04-B2-F2 — A carried procedure cannot name an agent the same document creates; recorded only in TASK.md

- Kind: actionable. Severity: **medium**. Inspection.
- Requirement: spec Outcome ("A company's own procedures travel with the document, so an exported setup works when
  it is recreated"); the `blueprint_roundtrip_` check; the workflow's rule that a narrowing of the plan is recorded
  where later phases read it (as `10B-C004` did for design 4).
- Evidence:
  - The read compiles before any step runs, and `capture_agents_on`
    (`workflow/agent_publication.rs:48-75`) needs each named agent to exist with a published revision. B2
    refinement 1 (b) states the result: "a source can name only agents that exist before the apply".
  - The round-trip test's procedure names no agent, so it does not meet this.
  - The limitation is in TASK.md and HANDOFF.md only. COORDINATION is still r8; README has no note. p05 (the
    builder proposes documents) and p06 (samples and docs) will write documents with procedures.
  - Not listed at all: a carried source that calls another procedure pins that child's version id, which exists in
    one company only, and two carried procedures cannot reference each other in one apply.
- Consequence: the ordinary exported unit, whose procedures run the unit's own agents, cannot be recreated in a new
  company in one apply. The whole document is refused; the user must strip `procedures` and their bindings, apply,
  restore them and apply again, and the agents must have been published in between.
- This is a design question, not a patch I can prescribe. Options, for the author and the user to choose:
  1. Make it work: when a source names an agent the plan creates (or publishes), plan with what can be known
     (role requirements from a compile that takes the planned agent as present) and let apply's compile under the
     lock be the check, publishing the agent first as the responder path does (`publish_initial_on`).
  2. Keep the limit, but decide it as the plan's: a README note and a COORDINATION notice to p05, p06 and p07 with
     the three limits (selections, same-document agents and children, memory), and a refusal that says what to do
     ("apply the agents first"), with a code the UI can explain.
- Either way the phase should not close with the spec's Outcome unmet and unrecorded outside the phase records.

## 10B-P04-B2-F3 — `every` is accepted up to `i64::MAX` seconds, and the schedule owner panics adding it to the clock

- Kind: actionable. Severity: **low**. Inspection.
- Evidence: `src/application/blueprint/parse.rs:514` accepts `MIN_SCHEDULE_INTERVAL_SECONDS..=i64::MAX`.
  `workflow/schedules.rs:347-354` (`first_run`) computes `Utc::now() + chrono::Duration::seconds(secs)`; chrono
  0.4 panics in `Duration::seconds` beyond `i64::MAX / 1000` and in `DateTime + Duration` beyond its range (about
  8e12 seconds from now). The table has no upper check.
- Consequence: `every: 9000000000000` passes parse and plan and panics the task inside apply, under the company
  lock (the transaction rolls back on drop; the caller gets a 500). The product's own route has the same hole; the
  blueprint is a second, scriptable way in and states the bound explicitly.
- Suggested fix: bound `every` at parse to what the scheduler can represent (for example ten years), and the same
  bound in `ScheduleUseCases::validate_write` so both paths share it.

## 10B-P04-B2-F4 — Export fails whole when the procedures do not fit, where it exported before B2

- Kind: actionable. Severity: **low**. Inspection.
- Evidence: `unit_procedures` returns `too_large` when the units manage more than `MAX_PROCEDURES` (64);
  `export.rs:100-106` refuses a document over `MAX_DOCUMENT_BYTES` (262,144), which now includes every procedure's
  full source (the shipped ones are 2 to 4 KiB each; the editor accepts 256 KiB).
- Consequence: a unit, and above all the root, with a few dozen procedures or a few large ones cannot be exported
  at all, though its structure, agents and bindings exported before this batch. There is no way to export without
  the procedures.
- Suggested fix: degrade instead. When the procedures do not fit, leave them (largest first, or all) out and list
  each in `omitted` with a reason; their bindings stay as `procedure: {id}`, which is valid at home. If refusing is
  the decision, record it with the other limits of F2.

## 10B-P04-B2-F5 — Functions over the length rule in this batch

- Kind: actionable. Severity: **low**. `src/AGENTS.md:41` (~80 lines), `:159` (~1,000 lines a file).
- Evidence (lines): `plan/procedures.rs::disposition` 93; `plan/bindings.rs::resolve_binding` 91 (79 at B1);
  `export.rs::binding` 86; `blueprint_plan.rs::read` 88; `blueprint_apply/mod.rs::apply_step` 132 (112 at B1, a
  flat dispatch). Files: `document.rs` 1,062 and `document_tests.rs` 1,084 crossed 1,000 in this batch;
  `plan_tests.rs` 2,018.
- Suggested fix: split `disposition` (the live checks are a natural second function) and `resolve_binding` (the
  procedure arm); move the binding and schedule types out of `document.rs`; split the test files by subject.
  `apply_step` may stay if its arms stay one call each.

## 10B-P04-B2-S1 — optional notes

- Kind: optional.
- The competing test accepts three outcomes but does not show that more than one occurred in its three rounds;
  both futures run on one test thread. It proves "never half-written" for whatever interleavings happened.
- `blueprint_schedule_an_archived_units_desk_is_refused_with_unit_archived` drives the schedule owner through the
  product's persistence, not a blueprint (refinement 5 says so). The planner plans nothing for a unit left
  archived, so a blueprint cannot reach the owner's refusal; the name promises more than the test does.
- A schedule on a binding that cannot be scheduled (the owner's `check_binding` incompatibility, for example a
  workflow that needs a message) is found at apply as an `Operation` refusal, not at preview.
- Resuming a paused one-off whose time has passed (`SetScheduleEnabled`) is not refused by r2.8's rule, which
  covers created and changed cadences; it fires at once, as the product's resume does.
- An `UpdateProcedure` operation carries the old and new source in full, so a preview can return up to 64 live
  sources of 256 KiB each. The application record keeps a compact summary, so only the preview response grows.
- The plan read compiles carried sources for anyone who manages the target, without the editor's
  `authorize_publication_on`. Apply authorizes before it writes. The preview can therefore tell such a person
  whether an agent slug or a definition version exists in the company.
- Up to 64 sources are compiled in the read under the company lock at apply, and each changed one again at
  publication. Fine at the shipped sizes; F1's fix removes the unchanged ones.

## Resolution updates, round `10B-P04-B2-R2` (appended; originals above are unchanged)

Rechecked at digest `71a53c941d923cea63aed660b9e42ac8d5a7fdca47c4a4937cbbb5bdc2decaf2`.

- `10B-P04-B2-F1`: **fixed**. `disposition` finds the live definition first; `live_disposition` returns
  `Unchanged(published)` on equal title, description and source before it consults the compile, and a binding of
  it takes the publication's requirements and resources. The compile's `Err` reaches only create and change. The
  read still compiles every entry, but a diagnostic is data there, not an error (`carried_procedure_on` returns it;
  `capture_on` skips a child it cannot find). Test is pure; adequate, since the decision is in the pure planner.
- `10B-P04-B2-F2`: **fixed for agents; the rest decided and recorded.** The design call (option 1 for agents,
  option 2 for selections, memory and foreign child pins) is sound: it meets the spec's Outcome for a unit whose
  procedures run its own agents, and what remains cannot be stated in the format at all. `capture_agents_on`
  gives an assumed key a preview identity only when the company has no such agent; the editor and provisioning
  pass an empty set; apply compiles with an empty set, so the real compile under the lock is the check, and the
  version's `agent_ids` is the real agent (asserted). README decision 8 and notice `10B-C005` r1 (COORDINATION r9)
  carry the three remaining limits to p05, p06 and p07.
- `10B-P04-B2-F3`: **fixed**. One bound (`MIN`/`MAX_INTERVAL_SECONDS`, 60 s to 10 × 366 days) in the use case,
  derived by parse; both refuse above it.
- `10B-P04-B2-F4`: **fixed**. Export tries the document with procedures, and when they are more than 64 or the
  result does not re-import, writes it without them, each as `procedure_left_out`. The read stops at 65.
- `10B-P04-B2-F5`: **fixed**, and the reason for keeping `apply_step` **stands**: an exhaustive match over
  `Operation` whose arms are single calls is a dispatch table; splitting it trades a compile-time guarantee for a
  line count. The rule's trigger is "to act, not to debate", and the action here is to keep arms one call each.
  Files are under 1,000 lines except `plan_tests.rs` (1,982, not grown by p04; for p07 or a later cleanup).
- `10B-P04-B2-S1`: dispositions accepted.

### Optional, no ID

- An agent that already exists in the company without a published revision, stated in the document and named by a
  carried source, is still refused ("must be published"): `assumed` applies only when there is no agent row, and
  `publish_created_agents_on` publishes only agents this apply created. The message says what to do. Since
  `CreateAgent` already publishes (`save_and_publish_on`), `publish_created_agents_on` is a safeguard, not the
  mechanism.
- Export degrades on the canonical JSON size; `encode` can still refuse a YAML rendering that is larger than the
  JSON. The window is narrow and predates B2.
- Past 65 procedures the omission list is truncated, as the variant's comment says.
