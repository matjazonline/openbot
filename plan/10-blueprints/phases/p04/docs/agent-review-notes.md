# Reviewer notes — phase 10B-P04 (Procedures, bindings and schedules)

## `10B-P04-D1-R1-N1` — architecture gate, decision `10B-P04-D1` r1 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run (medium not controllable).
- Inputs verified from the records directory against
  [logs/10B-P04-D1-R1-inputs.sha256](logs/10B-P04-D1-R1-inputs.sha256) (4 OK): TASK.md `456013ff20d32b8114e9d3454c2c2d4280d20eb9936ed98aa70f738a6faf3871`, README.md,
  `04-procedures-bindings-and-schedules.md`, COORDINATION.md r7. HEAD `964626c3`. No p04 code; inspection of
  the decision against the existing owners. Nothing was executed.

### Trace facts checked against code

- C2: `role_binding::check_on` refuses only a missing department (`role_binding.rs:15-38`); `resolve_role` is
  pure and nearest-holder (`application/workflow/roles.rs:56-133`); `role_references()` is the compiled
  bundle's list (`compiler/compile.rs:74`). **Confirmed.** Admission's use of it differs from D1.3 (F5).
- C5: `check_run_as` (`bindings.rs:222-258`). **Confirmed**, with the "chosen" nuance (F4).
- C6: `managing_department_id` NOT NULL, immutable by trigger (`init_schema.sql:21288`); `save_draft_on(…,
  managing_department)` and its `pub(super)` form with no authorization; `save_draft`/`publish` authorize in
  the caller (`definitions.rs:159-205`). **Confirmed.**
- C7: PK `(company_id, id)` for definitions, versions and bindings. **Confirmed.** `workflow.identity` and
  `rebase_workflow_id` were not read.
- Owners: `save_binding_on` (`bindings.rs:46-112`) with the checks D1.4 lists, in that order. **Confirmed**,
  except the two differences from `configure` in F3. `insert_copy` opens its own transaction and sets the
  managing department from the actor's placement, which D1.4 changes to the desk's unit (accepted).
  Schedule writes each open `management::begin` (`schedules.rs:358-475`); authority is
  `authorize_association_on` on the channel. **Confirmed.** `provisioning_native.rs` read only at
  `provision_workflow_on`'s template composition (lines 169-211).

### Gated decisions

- D1.1 narrowing: accepted on substance; to be recorded (F8).
- D1.2 classification: the automatic class and the responder-by-provisioning-record test are accepted; the
  template class is not (F1).
- D1.3: operations and phases accepted; `RunAs` and multi-authority to be specified (F4); role check (F5).
- D1.4: binding path accepted subject to F2 and F3; responder path accepted as described (not traced beyond
  the lines above); per-binding template copy accepted (it departs from 04A.1's "published for the company if
  it is not yet", and each copy shows in the procedure list; say so); keeping the document's id accepted with
  F7's consequence.
- D1.5: accepted; `department-lead` left out for the stated reason.
- D1.6: incomplete (F1, F2, F6).
- D1.7: the company lock serializes publication and apply (both authorize under it); the draft gap is F7.

### Not covered

- `provisioning_native.rs` beyond lines 169-211, `bootstrap_native_on`, `configure_reply_on`,
  `AgentWorkflow` composition/decomposition, the catalogue (`TemplateCatalogue::shipped`, C8), the fixture
  sources, `BUILDER_STEP_TYPES` (C11), `follow_department_lead_on` (C4), `supported_publication`,
  `resources::check_readiness`, `authorize_association_on`'s rule, and the schedule write bodies were not
  read. C1, C3, C4, C8–C12 are taken from the author's trace.

### Outcome

**Changes requested for `10B-P04-D1` r1.** Actionable: `10B-P04-D1-F1`, `-F2` (medium), `-F3`…`-F8` (low).
Findings in [agent-review-findings.md](agent-review-findings.md). Freshness at return: inputs and HEAD
unchanged.

### Process and instruction feedback

- F1 and F2 are both "what does a live row hold that the format does not say". Candidate instruction for a
  format gate: list every column of each stored row the format represents, with its disposition (carried, kept,
  omitted, refused).

## `10B-P04-D1-R2-N1` — recheck, decision `10B-P04-D1` r2 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Inputs: `logs/10B-P04-D1-R2-inputs.sha256` checked from the records directory: README.md, the spec and
  COORDINATION.md OK; **TASK.md FAILED** (R2-F2). Reviewed TASK.md at `b8232873…f34406`. HEAD `964626c3`.
- Rechecked F1–F8 by ID against r2.1–r2.7, the README note under design 4 and notice `10B-C004`. New code read:
  `use_cases/schedule.rs:195-224` (`validate_write`) and `workflow/schedules.rs:342-352` for the one-off rule.
  Everything else reuses round R1's inspection; the R1 "not covered" list stands.
- To check at the batch reviews: `SourceIdentity` compared against the published source (not the draft); that
  `prepared_configuration` takes resources and escalation from the live state and nothing else changes them;
  `Authority::All` in `permitted` and in the permitted-matches test for binding and procedure kinds; the role
  requirement function shared with admission, not copied; the digest inputs of r2.6; every use-case-level
  validation above an extracted owner (the p03 `F1` class).

### Outcome

**Changes requested for `10B-P04-D1` r2**, narrowly: `10B-P04-D1-R2-F1` (low, the past one-off) and
`10B-P04-D1-R2-F2` (low, the pin). F1–F5, F7 and F8 are closed; F6 is closed except for R2-F1. Freshness at
return: README, spec, COORDINATION and HEAD unchanged; TASK.md as stated above.

## `10B-P04-D1-R3-N1` — recheck, decision `10B-P04-D1` r2 (r2.1–r2.9) (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Inputs verified against
  [logs/10B-P04-D1-R3-inputs.sha256](logs/10B-P04-D1-R3-inputs.sha256) (4 OK); TASK.md `106279e8126a76363fb0a94d20c09bd16108039fd33d25c446029b6064f74575`; HEAD `964626c3`.
- Rechecked `10B-P04-D1-R2-F1` and `-R2-F2` against r2.8 and r2.9. No new code read; r2.1–r2.7 reuse round R2,
  and the R1 "not covered" list stands. Inspection only.
- Added to the batch-review list: `now` is read with the inputs and excluded from the digest, and an unchanged
  overdue one-off is not refused (only created or changed ones are).

### Outcome

**PASS for decision revision `10B-P04-D1` r2 (r2.1–r2.9)**, TASK.md `106279e8126a76363fb0a94d20c09bd16108039fd33d25c446029b6064f74575`. No open finding from rounds R1–R3.
Freshness at return: the four pinned inputs and HEAD unchanged.

## `10B-P04-B1-R1-N1` — batch review, p04 B1 (desk bindings, role templates, role check) (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run (medium requested, not controllable).
- Artifact: base `964626c3f5a68a2c54b769016e85181c4499357f`, digest
  `9d43762fb8dd6b2cb3778a2f600a5f670e3bfa2c28c5ed0a0a880f9d7029fd10` (exclusion `plan/10-blueprints/phases/p04/docs`),
  recomputed at start and at return. Inputs: [logs/10B-P04-B1-R1-inputs.sha256](logs/10B-P04-B1-R1-inputs.sha256),
  4 OK. Evidence manifest validated against the digest (2 PASS, 2 FAIL declared).
- Requirements used: README decisions 7 and 8 and design 4's note; p04 spec; TASK.md gate r1, r2, r2.8–r2.9,
  "B1 refinements", "B1 checks"; COORDINATION r8; AGENTS.md files.

### Read in full

`plan/bindings.rs`; `blueprint_apply/bindings.rs`; `workflow/provisioning_blueprint.rs`; `blueprint_bindings.rs`;
`blueprint_binding_tests.rs`; export's binding code (`export.rs:273-375`); the `workflows` read in
`blueprint_plan.rs`; `plan::names`, `plan`, `permitted`; the binding operations in `operation.rs`; the diffs of
`roles.rs`, `agent_manifest/roles.rs`, `definitions.rs`, `provisioning.rs`, `provisioning_native.rs`,
`provisioning_department.rs`, `contracts.rs`, `lifecycle/provisioned.rs`; owners and SQL they rest on
(`check_run_as`, `management_role_on`, `authorize_target_on`, `workflow_creating_department`,
`unit_management_role`).

### Confirmed

- Classification order and exclusion of automatic bindings (thread, agent-owned, `department:` record) in one
  tenant-scoped read shared by plan and export; a template is recognised from the **published** source rebased,
  at the catalogue's revision (r2.1).
- `prepared_configuration` takes resources, escalation and active from the live state; a new binding with resource
  slots is refused in plan and again in the owner (r2.2). `configure_binding_on` runs `selectable_version_on`
  first; `set_binding_active_on` re-reads it when activating.
- `Authority::All` and `RunAs` in `permitted`; `RunAs` only when chosen, as `check_run_as` computes it; the
  owner-only rule is the company owner in both. The run-as must manage the unit in plan and in the owner under
  the lock.
- Role requirements: plan uses `bundle_role_requirements` (root and frozen children) and `need_of`, which
  admission now calls; `resolve_role` is shared. Admission keeps its own traversal of the closure; the rule that
  can drift (`need`) is the shared one.
- The `repoint_on` and `selectable_version` refactors are behaviour-preserving (`revised`, `publish_draft_on`,
  `insert_copy_on`).
- Digest covers template revision and procedure version; the default run-as (applying person) is outside it.
- All writes are inside the apply savepoint; refusals from the owners return before commit.

### Not covered, or covered thinly

- `document.rs` types and `parse.rs` binding validation: read by outline and through the parse test, not line by
  line. `plan/channels.rs`, `blueprint_apply/channels.rs`, `infra/setup.rs`, `infra/workflow/services.rs`,
  catalogue yaml and `templates/tests.rs`: not re-read this round (catalogue behaviour taken from the 48 passing
  template tests in the author's log).
- `plan_tests.rs` and `export_tests.rs` binding tests: names and selected bodies only.
- Nothing was run against a competing claimant; B1 adds no lock protocol (steps run under p03's).
- F1 and F2 are derived from the code and SQL, not reproduced, since I may not add tests.

### Evidence

- Reviewer run: `cargo +1.95.0 test --locked --offline --lib -- blueprint_binding` 5 passed; the two declared
  intermittent tests alone, three runs, all passed ([logs/10B-P04-B1-R1-reviewer-tests.txt](logs/10B-P04-B1-R1-reviewer-tests.txt)).
- Clippy FAIL: the ten findings are in files without working-tree changes. Accepted as declared.

### Outcome

**Changes requested.** Medium: `10B-P04-B1-R1-F1` (stated steps make the document un-replannable), `-F2` (template
copy authorized by the creating department). Low: `-F3` (acting person in the digest), `-F4` (republish without
definition authorization), `-F5` (claimed but unexercised checks; the open gap does not block by itself but must
be declared or run), `-F6` (function length). Optional: `-S1`.

## `10B-P04-B1-R2-N1` — recheck, p04 B1 corrections (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Artifact: base `964626c3`, digest `57b6dd5ff2339c714a3a3c9c958574ef1dc6c8df4ba201492e4bbf222865b77d`, recomputed
  at start and at return. Inputs [logs/10B-P04-B1-R2-inputs.sha256](logs/10B-P04-B1-R2-inputs.sha256) 4 OK.
  Manifest valid: 3 PASS, 2 FAIL (first-run timing test; clippy in unchanged files), 1 NOT EXERCISED (admission
  harness, owed in B2).
- Scope: the correction delta by finding ID. Read: `provisioning_blueprint.rs` (provision, republish, template
  copy), `blueprint_bindings.rs::form`, `reply_params_on`, `plan/bindings.rs` `create_binding` / `form_changes`,
  `blueprint_apply/bindings.rs` `create` / `update`, the parse bound, export's steps, the three new DB tests and
  the provisioning-record constraint. Not re-read: everything R1 covered that the dispositions do not name; the
  planner and export pure tests by name and result only.
- Reviewer run: 12 passed (`blueprint_binding`, `blueprint_plan_binding`, `blueprint_export_bindings`,
  `blueprint_apply_timing`), [logs/10B-P04-B1-R2-reviewer-tests.txt](logs/10B-P04-B1-R2-reviewer-tests.txt). One
  read-only query measured `jsonb` text expansion (3,045 → 3,805 bytes).
- For the B2 review: the admission harness test owed by `R1-F5`; `R2-F1` if deferred.

### Outcome

**Changes requested, narrowly**: `10B-P04-B1-R2-F1` (low). R1 `F1`–`F6` are fixed; `S1` dispositions accepted.
Optional `10B-P04-B1-R2-S1` (timing test) does not block.

## `10B-P04-B1-R3-N1` — recheck, `R2-F1` correction (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Artifact: base `964626c3`, digest `632fda4885c1e8eac49ebc94a3681785b4ccfc65c5ca2a23f4dcb5dfa5315234`, recomputed
  at start and at return. Inputs [logs/10B-P04-B1-R3-inputs.sha256](logs/10B-P04-B1-R3-inputs.sha256) 4 OK.
  Manifest valid: 1 PASS, 2 FAIL (timing test under load; clippy in unchanged files), 1 NOT EXERCISED (admission
  harness, B2).
- Scope: the delta only: the constant and its comment in `parse.rs`, and
  `blueprint_binding_responder_steps_at_the_bound_fit_the_record`. Nothing else re-read.
- Reviewer run: `blueprint_binding` 9 passed
  ([logs/10B-P04-B1-R3-reviewer-tests.txt](logs/10B-P04-B1-R3-reviewer-tests.txt)). One read-only query measured
  the rendering of `1e300` and `1e-300`.
- Still owed at the B2 review: the admission harness test (`R1-F5`).

### Outcome

**Changes requested, narrowly**: `10B-P04-B1-R3-F1` (low). The separator case of `R2-F1` is fixed and tested; the
1.5× bound I proposed does not hold for exponent numbers.

## `10B-P04-B1-R4-N1` — recheck, `R3-F1` correction (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Artifact: base `964626c3`, digest `14d7f041ed79ed457fdf53b5e1e1d2fc97acbd5903e4357fda644ef57199319d`, recomputed
  at start and at return. Inputs [logs/10B-P04-B1-R4-inputs.sha256](logs/10B-P04-B1-R4-inputs.sha256) 4 OK.
  Manifest valid: 2 PASS, 2 FAIL (timing test under load; clippy in unchanged files), 1 NOT EXERCISED (admission
  harness, B2).
- Scope: the delta only: the two measuring queries and `oversized` in `provisioning_blueprint.rs`, the re-export,
  the parse comment, the added test assertions. Nothing else re-read; R1's "not covered" list stands for B1.
- Reviewer run: `blueprint_binding` 9 passed
  ([logs/10B-P04-B1-R4-reviewer-tests.txt](logs/10B-P04-B1-R4-reviewer-tests.txt)).

### Outcome

**PASS** for p04 B1 at digest `14d7f041ed79ed457fdf53b5e1e1d2fc97acbd5903e4357fda644ef57199319d`. No open finding
from rounds R1–R4. Owed: the admission harness test in B2 before p04 acceptance; the timing test at p07.

## `10B-P04-B2-R1-N1` — batch review, p04 B2 (carried procedures, binding schedules, round trip) (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run (medium requested, not controllable).
- Artifact: base `964626c3f5a68a2c54b769016e85181c4499357f`, digest
  `8dbbaf898afecddfb14f052f06b79bb3a1959f1f87933d9fd7af90784d9774d9` (exclusion `plan/10-blueprints/phases/p04/docs`),
  recomputed at start and at return. Inputs [logs/10B-P04-B2-R1-inputs.sha256](logs/10B-P04-B2-R1-inputs.sha256)
  4 OK. Manifest valid: 5 PASS, 1 FAIL (pre-change baseline, the p01 unknown-field assertion), 2 NOT EXERCISED.
- Requirements used: README decisions 7 and 8; spec `04-procedures-bindings-and-schedules.md` (04B, 04C, focused
  checks, Outcome); TASK.md gate r1, r2 (D1.1, D1.3, D1.4, D1.6, D1.7, D1.8 B2, r2.3–r2.8), "B2 implementation
  progress", "B2 refinements" 1–7, "B2 checks", "B2 verification mapping"; COORDINATION r8; AGENTS.md files.

### Read in full

`plan/procedures.rs`; `plan/schedules.rs`; `blueprint_apply/procedures.rs`; `blueprint_apply/schedules.rs`; the B2
part of `workflow/provisioning_blueprint.rs` (`carried_procedure_on`, `stored_source`, `publish_procedure_on`,
`procedure_bundle_on`); the diffs of `workflow/schedules.rs`, `use_cases/schedule.rs`, `agent_publication.rs`,
`child_publication.rs`, `lifecycle/contracts.rs`; `blueprint_bindings.rs` `desk_schedules` and `unit_procedures`;
the `workflows` read in `blueprint_plan.rs`; export's schedules, procedures and `written_key`; parse's procedure and
schedule validation; `holders_after`; the binding planner's B2 changes; `role_blueprint_runtime_tests.rs`; in
`blueprint_carried_tests.rs` the competing, archived-unit and round-trip tests. Product paths compared:
`DefinitionService::save` / `publish` / `compile`, the persistence `save_draft` / `publish` / `publish_on`, the
three publication directory layers and their composition, `ScheduleUseCases::create_schedule` and `validate_write`,
`compile_bundle`, `capture_agents_on`, the deployment's refused kinds.

### By refinement

1. Carried compile without selections: as described; the layers and their order match the production directory
   minus HTTP and MCP. The blueprint deployment always refuses the memory kinds. Consequences are `F1` and `F2`.
2. `Unit(stating unit)` for a new procedure: consistent with B1 `R1-F2`; apply authorizes before the save.
3. No rebase when the id is already named: correct; `stored_source` is used by the read and its result is what
   apply saves, so the compared and stored texts are the same.
4. `holders_after` seeds a new unit's lead from `CreateUnit.lead`: correct, and the admission test covers it.
5. `unit.archived` propagates from the owner: true of the owner; a blueprint cannot reach it (`S1`).
6. Three outcomes in the competing test: each is a legitimate serialization; see `S1` on what the test shows.
7. `unit.workflows` as the unknown field: fine.

### r2.8, validation above the extracted owners

- Schedules: the use case is `authorize` (application level), `validate_write`, then persistence. Apply calls
  `validate_write` then `create_on` / `update_on` / `set_enabled_on`, which hold the persistence checks in the
  product's order (channel authority, active desk, not a room, binding compatibility; `managed`, channel unchanged,
  active desk, compatibility; `managed`, active desk when enabling). The product methods are now `begin` + `_on` +
  commit. Equivalent.
- Procedures: the editor is authorize, `DraftContent::check`, draft CAS, `save_draft` (authorize, creating
  department), then publish: authorize, key replay, `check_draft`, `compile`, `publish` (authorize, `publish_on`).
  Apply is `check`, authorize (`Unit` or `Definition`), revision CAS, `save_draft_on`, compile, `publish_on`.
  Differences: check before authorize (no effect on the outcome), the creating department replaced by the stating
  unit (refinement 2), the compile's directory (refinement 1), and the editor's memory gate, which is unreachable
  because memory kinds are always refused here.
- `capture_agents_on` and `capture_on`: the product wraps each in `authorize_publication_on`. Apply authorizes
  before them. The plan read does not (`S1`).

### Confirmed

- Revision CAS: `UpdateProcedure` carries revision, version and content hash in the digest; apply plans again under
  the lock and the owner re-checks the revision; `publish_on` re-checks the draft.
- No delete: no operation deletes a schedule; an unnamed schedule is left; a partial list plans nothing for the rest.
- Past one-off: created or changed `at` at or before the database's `now` is refused at `….at`; `now` is outside
  the digest; an unchanged overdue one-off is not refused.
- Export determinism: bindings sorted by `(form, key)`, schedules by name, procedures by id; company-wide, spent,
  ambiguous and unwritten-binding schedules go to `omitted`.
- `Authority::Definition` in `permitted` reads the management set from the inputs.

### Not covered, or covered thinly

- `operation.rs`, `document.rs`, `canonical.rs` and `preview.rs` changes: by use, not line by line.
  `blueprint_apply/mod.rs` dispatch arms: read by grep. `plan_tests.rs`, `export_tests.rs`, `document_tests.rs` B2
  tests and the first three `blueprint_procedure_` DB tests: names and the author's log only.
- `F1` and `F2` rest on reading the compile path and the author's own statement of the limits; I did not reproduce
  a refused export.
- The chrono panic in `F3` is from the library's documented behaviour, not run.

### Evidence

- Reviewer run, own target dir (`scratchpad/target-rb`): `cargo +1.95.0 test --locked --offline --lib --
  blueprint_procedure blueprint_schedule blueprint_roundtrip blueprint_binding_roles`, 13 passed, including the
  competing test, both round trips and the admission test owed from `10B-P04-B1-R1-F5`
  ([logs/10B-P04-B2-R1-reviewer-tests.txt](logs/10B-P04-B2-R1-reviewer-tests.txt)).
- Author's logs: `blueprint schedule` 175 passed; owners 600 passed, 2 ignored; stack budget 105 passed at 2 MiB;
  the baseline FAIL is the one p01 assertion refinement 7 explains.
- `10B-P04-B1-R1-F5` (admission harness): **closed** by
  `blueprint_binding_roles_a_role_template_on_a_new_units_desk_runs_its_lead_at_admission`.

### Outcome

**Changes requested.** Medium: `10B-P04-B2-F1`, `10B-P04-B2-F2`. Low: `-F3`, `-F4`, `-F5`. Optional: `-S1`. The
schedule half (04B) and the mechanics of carrying a procedure (CAS, authority, owners, export order) are sound; the
findings are about what a carried source may contain and what an export of real procedures does. Freshness at
return: digest and the four pinned inputs unchanged.

## `10B-P04-B2-R2-N1` — recheck, p04 B2 corrections (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run.
- Artifact: base `964626c3`, digest `71a53c941d923cea63aed660b9e42ac8d5a7fdca47c4a4937cbbb5bdc2decaf2`, recomputed
  at start and at return. Inputs [logs/10B-P04-B2-R2-inputs.sha256](logs/10B-P04-B2-R2-inputs.sha256) 4 OK
  (COORDINATION r9 with `10B-C005` r1). Manifest valid: 5 PASS, 2 NOT EXERCISED (refused-by-design carried
  sources; the p03 timing test owed to p07).
- Scope: the correction delta by finding ID. Read: `plan/procedures.rs` `disposition` / `live_disposition`;
  `agent_publication.rs` `capture_agents_on`; `provisioning_blueprint.rs` `publish_procedure_on`,
  `publish_created_agents_on`; the `assumed` wiring in `blueprint_plan.rs` and `plan::names`; `export.rs` `export`
  / `document`; the interval bounds; `child_publication::capture_on` failure modes; `blueprint_apply/agents.rs`
  (create publishes); the new agent DB test; README decision 8 note; notice `10B-C005`. File and function sizes
  re-measured. Not re-read: the moved test files beyond their results; `document/` split by size only.
- Reviewer run, own target dir: 17 passed (`blueprint_procedure`, `blueprint_schedule`, `blueprint_roundtrip`,
  `blueprint_binding_roles`, `blueprint_export_procedures`, `validate_write`),
  [logs/10B-P04-B2-R2-reviewer-tests.txt](logs/10B-P04-B2-R2-reviewer-tests.txt).

### Outcome

**PASS** for p04 B2 at digest `71a53c941d923cea63aed660b9e42ac8d5a7fdca47c4a4937cbbb5bdc2decaf2`. No open finding
from `10B-P04-B2-R1` or this round; `10B-P04-B1-R1-F5` was closed in R1. Carried to p07: the load-sensitive p03
timing test (`10B-P04-B1-R2-S1`) and the size of `plan_tests.rs`.
