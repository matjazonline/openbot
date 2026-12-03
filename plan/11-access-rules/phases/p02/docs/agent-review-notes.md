# Plan 11 p02 — reviewer notes

## 11A-P02-D1-R1-N1 — Architecture gate `11A-P02-D1` revision 1, 2026-12-02

- Reviewed at HEAD `a5c98fb3` with p01's accepted, uncommitted work in the tree. No code exists for p02; the
  gate text is TASK "Gate 11A-P02-D1 (revision 1)" with its Trace.
- Requirements read: `02-agent-home.md` in full; README proposal 2 by its heading only.
- Code read against the gate: `department/placement.rs` (both placement functions), the creation path in
  `company_agent.rs`, `create_agent_principal_on` and its lock in `participant.rs`, its production callers,
  `write_placement_on` and member removal in `department.rs`, the agent removal in `department/root.rs`, the
  head of `ELIGIBLE`, `agent_management_role` and `workflow_target_departments` in the init schema,
  `placement_target`, `written_agent` in the blueprint planner.
- Trace completeness: the writers and readers named match what I found. Not independently enumerated: every
  consumer of `agent_reaches`, and the blueprint `members` planner beyond `written_agent`.
- Not covered: `unit_reaches` and `agent_reaches` bodies; `chain_on`, `goals.rs` and `role_binding.rs` callers
  of the target-departments function beyond the Trace's description; the picker query; audit history effects
  of a move; nothing was run.
- Outcome: **changes requested** on revision 1: two medium findings (D1.4 and D1.2/D1.3), one optional note.
  D1.1, D1.5, D1.6, D1.7 and D1.8 raise no finding.
- Model as run: Fable 5.2 (`claude-fable-5-2`), low reasoning effort.

## 11A-P02-D1-R2-N1 — Gate `11A-P02-D1` revision 2 recheck, 2026-12-02

- Read revision 2 in full. Checked the names it relies on: `insert_company_agent_identity_on`,
  `AgentCreationPlacement`, `Authority::All` and `Authority::Agent`.
- Effect on unchanged decisions: D1.5 to D1.8 are untouched by the changes. D1.3(b) remains the only way a
  home changes besides unit deletion, and both need the destination's manager.
- Not covered: nothing was run; the onboarding path was not read (the gate says it moves root-homed agents as
  the owner); the UI that offers removal.
- Outcome: **PASS** on revision 2. Optional `11A-P02-D1-R2-S1`.
- Model as run: Fable 5.2 (`claude-fable-5-2`), low reasoning effort.

## 11A-P02-B1-R1-N1 — Batch review 02A–02B (`11A-P02-B1-R1`), 2026-12-02

**Identity.**
- Workflow implement-opus-reviewed-2_4; stage: batch review of B1 (02A–02B), round `11A-P02-B1-R1`; phase `11A-P02`.
  Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md); findings in [agent-review-findings.md](agent-review-findings.md).
- Reviewer: Fable 5.2 (`claude-fable-5-2`), a fresh agent for this round (not the gate reviewer). Effort is set by
  root (HANDOFF says high was requested); I cannot observe it from inside the session.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`; phase start, review base and HEAD
  `a5c98fb33fa4c53b2ed0d8fd885390d372dbad29`; everything is in the working tree. Artifact digest
  `b5c6721caf5798316aabf2f1fa9244643a6c68607e77dc647c67d206c47ff76f`, exclusion `plan/11-access-rules/phases/p02/docs`,
  confirmed with `snapshot.sh` before the review and again before returning (see "Freshness").
- Gate: `11A-P02-D1` revision 2 (passed earlier as `11A-P02-D1-R2`). Preserved prior work: p01 at `0edf5d38…`,
  separated by its TASK.md (the `heads_unit` function and its three callers, `ELIGIBLE`, the two `DISTINCT`
  child reads, `department_unit_head_tests.rs`, `knowledge_scope_a_lead_who_also_decides_…`); not re-reviewed.
- Coordination: `plan/11-access-rules/COORDINATION.md` r2 (`09892992…`); notice `11A-C001` r1 targets p03/p05 and
  does not apply. Requirements read in full: `README.md` (`3fd24122…`, with the 2026-12-02 rulings) and
  `02-agent-home.md` (`451d833c…`). Instructions read: root `AGENTS.md`, `src/adapters/persistence/AGENTS.md`
  (invariants, migration, database-test sections), `src/AGENTS.md` by heading only.
- Inputs pin `logs/11A-P02-B1-R1-inputs.sha256`: README, 02-agent-home, COORDINATION and the evidence manifest
  (`1a7736e4…`) match. TASK.md and HANDOFF.md do not (edited 20:02–20:03 after the 14:07 pin; now `d3c05357…` and
  `23090720…`). I reviewed TASK.md as it stands; the pinned text is not retained, so I cannot diff it (S1).

**Coverage and evidence.**
- Read the whole diff against `a5c98fb3` for every non-test file p02 touched, and every test diff except the
  ones listed under "lightly" below:
  - Schema: `department_members.agent_id`, `department_members_agent_home`, `guard_department_principal_kind`,
    `agent_reaches`, `agent_management_role`, `workflow_target_departments`, and the unchanged
    `workflow_definition_management_role`, `workflow_escalation_origin`, `guard_workflow_role_context`,
    `department_principal_demoted`.
  - Persistence: `write_placement_on`, `agent_home_on`, `require_agent_manager_on`, `remove_department_member_on`,
    `record_member_added_on`, `add_member_on`, `place_in_department_on`, `prepare_new_agent_placement_on`,
    `home_new_agent_on`, `rehome_agents_on` and `delete_department_on`, `assign_department_role_on`,
    `write_role_on`, `clear_sponsor_on`, `create_department_with_id_on`, `principals`, company-agent creation,
    the root removal in `department/root.rs`, onboarding's `complete`/`place`, the provisioning builder,
    blueprint apply (`agents.rs`, `units.rs`), `blueprint::addresses`.
  - Application and HTTP: `principal_choices` and its three callers, `removable_member`, the planner
    (`members`, `written_agent`, `check_homes`, `placing`, `permitted`, `agent_reach`, the `CreateUnit` lead),
    `preview::unit_label`, `PlanAgent::home`, the plan-input reads in `blueprint_plan.rs`, the export comment.
  - Docs: both changed documents, and a search of `docs/` for the replaced wording.
- Independent enumerations (not taken from TASK's Trace): every production `INSERT`/`DELETE`/`UPDATE` on
  `department_members` and `INSERT`/`UPDATE` on `department_roles`; every caller of the placement and role
  writers; every caller of `create_company_agent_on` and `create_agent_principal_on`; every non-test use of
  `agent_management_role`, `agent_reaches`, `workflow_target_departments`; every caller of `principal_choices`.
  Result: all role and membership writes for an agent pass `write_placement_on` except the sponsor successor
  (an existing holder's flag only) and the deletion re-home; the picker has two room callers TASK does not
  name (F1).
- Assumptions challenged: that a home at the root is neutral for an unplaced agent (it is not: F2, F3 Builder);
  that "role step" covers every way the planner gives an agent a role (it misses `CreateUnit.lead`: F4); that
  the move's grant sync is proven (F5); that the lock order of creation still ends with the gates on every
  path (S1, onboarding).
- Criterion-to-assertion check, by reading each test body:
  - 02A.1 one membership: `department_schema_refuses_…` and `agent_home_one_membership_…` hit the constraint by
    raw insert — established. Creation at the root and in a unit — established (API, onboarding, provisioning
    builder, delegated builder tests also assert it).
  - 02A.2 both managers, `NotFound`, recheck under the lock: `agent_home_takeover_is_refused_as_not_found` goes
    through the use case and the port for member and role — established; A's mutation M1 fails it.
  - 02A.3 and `workflow_definition_management_role`: established in
    `agent_home_management_reach_and_run_unit_follow_the_home` and the two renamed `manages_unit_`/
    `delegated_admin_agent_` tests. Publish is exercised; a draft edit is not (same predicate; inspection).
  - 02A.4 reach: home, role unit and its ancestor, elsewhere, archived home — established. An archived role
    unit is not exercised (same filter; inspection).
  - 02A.5 run unit: established (`run_units`, `memory_scope_admission_…_follows_the_agent_home`,
    `run_scope_native` matrix).
  - 02B picker: established for the department manager; the room pages are not covered (F1).
  - `agent_home_competing_`: two moves and move-versus-publish in both queue orders behind a held company
    row, in `own_database` — established, resting on the lock queue order as p01's test does.
  - D1.9: three of the gate's five cases asserted (F4).
- Removed-test dispositions: the diff removes six test names and TASK maps each to a rename; I confirmed the
  six and their replacements in the diff and the binary's `--list` (5611 tests). Two replacements drop a
  behaviour rather than move it (the ambiguity refusals `binding.role_needs_department` /
  `binding.memory_scope_needs_desk` on a roster write): intended, since ambiguity cannot arise; the archive
  refusal is kept.
- Stand-in limits I rely on or name: `blueprint_tool_refuses_outside_the_run_unit_…` uses a company-associated
  run no creation path produces (F3); raw-SQL fixtures move agents by delete+insert without the grant sync.
- Checks executed by me at this digest (toolchain 1.95.0, `target-b3`, tests on `openbot_p11p02_mac02_test`):
  - `cargo +1.95.0 test --locked --offline --lib -- agent_home_ manages_unit_ delegated_admin_ run_scope
    memory_scope_ direct_binding_ unit_archive_ department_ blueprint_ provisioning_ administration_audit_
    api_agents_ agent_default_desk_onboarding` → 582 passed, 0 failed, 6 ignored
    (`logs/11A-P02-B1-R1-reviewer-focused.txt`). Family sizes from `--list`: `agent_home_` 7, `manages_unit_` 6,
    `delegated_admin_` 79, `memory_scope_` 80, `direct_binding_` 8, `unit_archive_` 49, `department_` 144,
    `blueprint_` 173, `provisioning_` 56.
  - `… -- room_ channel_call role_snapshot direct_role memory_ agent_history_e2e_process_crash unit_head_
    company_departments knowledge_scope_` → 892 passed, 1 failed, 14 ignored
    (`logs/11A-P02-B1-R1-reviewer-focused-2.txt`; a first attempt ran 0 tests because zsh did not split my filter
    variable, and the log says so). The failure is
    `agent_history_e2e_process_crash_before_successor_wakeup_recovers_by_poll_without_releasing_successor`: the
    child returned without reaching its crash barrier (`agent_history_process_driver.rs:120`).
  - The crash family alone, three times: 3 passed each time (`logs/11A-P02-B1-R1-reviewer-crash-isolated.txt`).
  - `check-evidence.py … --expect-artifact b5c6721c…` → valid (6 PASS, 2 FAIL declared).
- Checks inspected, not rerun: A's mutation log (M1, M2 detected), fmt, diff-check, clippy, both full-lib runs.
  Full run 2 has four failures: `doop_agent_current_preparation_reaches_ready_before_model_io` is unrelated and
  pre-existing (expects 7, constant is 9; recorded in plan 10's final verification). The other three
  (`cloudroom_e2e_cut_points_…`, `doop_agent_observe_policy_…`, `agent_history_e2e_process_crash_before_successor_…`)
  passed twice in isolation in A's log. The crash test is in a family whose fixture this phase edited (the crash
  child's app domain), so I reran it: it failed once among 907 parallel tests and passed three times alone. The
  same child panic ("the actual worker must reach the required crash barrier") is recorded before this plan in
  `plan/agent-workflow-call/phases/p06/docs/TASK.md:277-283`, where it was kept as an unresolved intermittent;
  `10B-P05-B2-focused.txt` shows the same test failing one step earlier (before `AH_PROCESS_PREPARED`), which is
  not quite "the same way" as TASK says. Conclusion: an inherited load-sensitive intermittent, not shown to be
  caused by this phase and not proved unrelated; it stays a verification gap, not a finding. The other two I did
  not rerun.
- Not exercised by anyone: the `department_members_agent` mismatch refusal; `removable_member` (no page test);
  a migration on a database other than the test database (TASK says so).
- Reviewed only lightly: the fixture-only diffs in `agent_history_*`, `channel_call_*`, `memory_tool_tests`,
  `provisioning_*_tests` (read for what they concede, not line by line); follow-reviewer state after a
  deletion's re-home; `src/AGENTS.md`.

**Outcome.** **Changes required.** Actionable: `11A-P02-B1-R1-F1` (medium), `-F2` (medium), `-F3` (low), `-F4`
(low), `-F5` (low). Optional: `-S1`. No finding disputes the core mechanism: the constraint, the manager recheck
under the lock, management, reach and the run unit are implemented as the gate says and their decisive tests hold.

**Process and instruction feedback.**
- Batch size: reviewable in one pass; about a third of the diff is fixture fallout, which is where F2 surfaced.
- Gate: D1.2/D1.7 were sound as mechanisms but the gate did not list what follows for a root home beyond desk
  grants (memory default, the Builder's reach); F2 and part of F3 originate there, F1 in the gate's contract
  list, F4 and F5 in the implementation and its tests.
- Useful in A's records: the fixture-change list is candid and was the fastest route to the behaviour changes.
  Misleading: listing changed production expectations ("Memory write scope: personal" → "unit:…") as fixture
  parity.
- Candidate instructions are recorded per finding (F1, F2, F3, F4); none is supported by more than this round.

**Freshness.** Rechecked before returning (2026-12-02, after my last test run): `snapshot.sh` gives base
`a5c98fb3…` and digest `b5c6721caf5798316aabf2f1fa9244643a6c68607e77dc647c67d206c47ff76f`; README `3fd24122…`,
`02-agent-home.md` `451d833c…`, COORDINATION `09892992…` (revision 2, one notice `11A-C001` r1 for p03/p05) and the
evidence manifest `1a7736e4…` are unchanged. No applicable requirement changed during the review. My writes are
confined to this notes log, the findings log, REVIEW.md and three files under `logs/`
(`11A-P02-B1-R1-reviewer-focused.txt`, `-focused-2.txt`, `-crash-isolated.txt`).

## 11A-P02-D2-R1-N1 — Gate `11A-P02-D2` revision 1 (private memory per agent), 2026-12-02

**Identity.**
- Workflow implement-opus-reviewed-2_4; stage: architecture gate, round `11A-P02-D2-R1`, decision `11A-P02-D2`
  revision 1; phase `11A-P02`; requested by the coordinator after the user's decision on `11A-P02-B1-R1-F2`.
- Reviewer: Fable 5.2 (`claude-fable-5-2`), the agent that ran `11A-P02-B1-R1`; effort is set by root and not
  observable from inside.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, HEAD `a5c98fb3`. No artifact digest applies: no D2
  code exists, and root is correcting F1 and F3–F5 in the tree during this round. I did not review that work.
- Decision text: TASK.md "Gate 11A-P02-D2 (revision 1)", TASK.md `66ed2f01…` when read. Copy as reviewed:
  `logs/11A-P02-D2-r1-decision-as-reviewed.md` (`ac9ddeeb…`).
- Coordination `COORDINATION.md` r2 (`09892992…`), README `3fd24122…`, `02-agent-home.md` `451d833c…`: unchanged
  since `11A-P02-B1-R1`; notice `11A-C001` does not apply. The user's decision exists only in TASK.md (F3).

**Coverage and evidence (inspection only; nothing was run).**
- Read against the decision: `workflow/run_scopes.rs` (`capture_on`, `capture_agent_on`, `insert_units_on`,
  `insert_personal_on`, `copy_child_on`, `native_on`, `rows_on`, `context_on`); the schema's
  `workflow_run_scopes` checks, `guard_workflow_scope_row`, `guard_workflow_scope_seal`,
  `workflow_native_scope_tuples`, `memory_agent_capture`; `memory_tools/ports.rs` `memory_write_scope`;
  `memory_tool_checkpoint.rs` `eligible_on` and `save_on`; `memory_tools/runtime.rs` save outcomes;
  `agent_history/capture.rs`, `recall.rs` (`capture_targets_on`, `ready_scopes_on`, `freeze_memory_on`),
  `preparation.rs` scope context; `workflow/memory_steps.rs` `step_scope_access_on`; `memory/capture.rs`
  `capture_view_on` and `set_capture_on`; `memory/tenants.rs` lock-order header and `lock_authority`;
  `workflow/authority.rs` `authorize_company`; `application/memory/settings.rs` by its types.
  `http/pages/company_memory.rs` only by size and callers: D2.4 mirrors the existing capture form.
- Independent enumerations: every non-test reader of `workflow_run_scopes` (Rust and SQL), every constructor of a
  `SaveIntent`/`CaptureIntent`, every use of `MemorySaveTarget::Default`.
- Confirmed as the decision says: the missing `write` row is valid for the table check and the seal guard; the
  preamble, the tool's default and explicit unit save (`memory.scope_unavailable`) and thread capture follow the
  acting agent's rows; reads are unchanged; the setter's shape and lock order match `set_capture_on`; no production
  code deletes a tenant row, so "tenant removed" means the company is gone.
- Assumptions challenged: that "private" narrows exposure (F1); that every consumer reads the acting agent's rows
  (F2: the workflow step reads the base rows; five other readers do too and are rightly unaffected); that the
  unlocked read needs no argument (F3: it is serialized by the company row).
- Not covered: the page markup and its route; whether any shipped template uses a `unit: own` memory step (a search
  found none outside tests and docs); the memory service's own behaviour for a principal namespace.

**Outcome.** **Changes requested** on revision 1: `11A-P02-D2-R1-F1` (medium), `-F2` (low), `-F3` (low); optional
`-S1`. D2.1, D2.2, D2.4 and D2.5 raise no finding beyond the additions in F3.

**Process and instruction feedback.** A gate was the right call: the table, the setter and the admission read are
costly to unwind. The decision would have been quicker to pass with an "Affected contracts" list like D1's; its
absence is where F2 and the docs gap in F3 come from. Candidate instruction recorded in F1; no other is supported.

**Freshness.** Rechecked before returning: README, `02-agent-home.md` and COORDINATION r2 unchanged; the gate
section of TASK.md still equals the retained copy (see the line appended below).
- Freshness result, 2026-12-02: gate section of TASK.md hashes to `ac9ddeebaf39a5f2` (equal to the retained copy); README `3fd24122fe2f`, `02-agent-home.md` `451d833c05ba`, COORDINATION `0989299299b0` unchanged. Decision revision still 1.

## 11A-P02-D2-R2-N1 — Gate `11A-P02-D2` revision 2 (recheck), 2026-12-03

**Identity.**
- Workflow implement-opus-reviewed-2_4; stage: architecture gate recheck, round `11A-P02-D2-R2`, decision
  `11A-P02-D2` revision 2; phase `11A-P02`; requested by the coordinator.
- Reviewer: Fable 5.2 (`claude-fable-5-2`), the agent that ran `11A-P02-B1-R1` and `11A-P02-D2-R1`; effort is set by
  root and not observable from inside.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, HEAD `a5c98fb3`. No artifact digest: no D2 code exists,
  and the working tree (B1-R1 corrections) was not reviewed, as instructed.
- Decision text: TASK.md "Gate 11A-P02-D2 (revision 2)", TASK.md `17f3e3c7…`; copy as reviewed
  `logs/11A-P02-D2-r2-decision-as-reviewed.md` (`280f44ff…`).
- README `3fd24122…`, `02-agent-home.md` `451d833c…`, COORDINATION r2 `09892992…`: unchanged.

**Recheck by finding.**
- `11A-P02-D2-R1-F1`: resolved. `capture_agent_on` already receives `desk` and takes the home branch exactly when
  `desk.is_none()` (`run_scopes.rs:122-136`; `workflow_target_departments`, schema 17433-17444, home branch requires
  `desk IS NULL`). A room turn is admitted with `AddressTarget::Desk(turn.room)` (`room_turns.rs:242`). A
  `channel.call` child captures a fresh desk scope (`children.rs:357`), so it is outside the setting too.
- `11A-P02-D2-R1-F2`: resolved by D2.3a and the D2.6 base-row assertion.
- `11A-P02-D2-R1-F3`: resolved, with the lock-order sentence it added raised as `11A-P02-D2-R2-F1`. Verified the
  claims revision 2 makes: `lock_authority` reaches `companies … FOR NO KEY UPDATE` (`workflow/authority.rs:81`); the
  page already prints "More agents are not listed." (`pages/company_memory.rs:188-189`); both docs files exist and
  `docs/workflow-operations.md:413-428` is where capture settings are described.
- `11A-P02-D2-R1-S1`: label, bound, who-sets-it and the Builder disposition taken; the tenant precondition kept.

**New in this round.** `11A-P02-D2-R2-F1` (low): D2.2's lock order reverses agent and tenant against
`memory/tenants.rs:3-4`, `memory/capture.rs:3-4` and `set_capture_on`. Optional `11A-P02-D2-R2-S1`.

**Assumptions challenged.** That the company row is held before the setting is read in every admission: true through
the authority locks for person-started admissions and through the base row otherwise; a run with no base rows relies
on the former (S1). I corrected my own R1 sentence here: "both callers insert a scope row before the read" holds only
when the base chain is not empty. That the scope guard's `FOR SHARE NOWAIT` could make an admission fail while a
setter runs: only on paths that take no earlier waiting lock, and `set_capture_on` already has the same effect.

**Not covered.** Nothing was run. The page markup, the memory service's behaviour for a principal namespace, and
whether `authorize_association_on` locks the company for every association kind (read for the desk and person
paths only).

**Outcome.** `11A-P02-D2-R1-F1` to `-F3` resolved. Revision 2 is **not passed as written** because of
`11A-P02-D2-R2-F1`; with D2.2 reading company → agent → tenant → privacy row I have no remaining objection, and I
can confirm that one line at the next round instead of a separate gate round.

**Process and instruction feedback.** The r2 header naming the rewritten parts made the recheck quick. No new
candidate instruction.

**Freshness.** Rechecked before returning; result on the next line.

- Freshness result, 2026-12-03: gate section of TASK.md hashes to `280f44ff03228c54`; README, `02-agent-home.md`, COORDINATION: `a78479396d96 451d833c05ba 0989299299b0 `.
- README changed during this round (`3fd24122…` at the start, `a7847939…` at 01:21 on 2026-12-03). The addition is the paragraph "Rulings on the agent home's consequences" that D2.7 calls for. I read it: it says outside a desk, owners and admins, and the Builder option recorded as open to change, which agrees with revision 2. It adds no requirement beyond the gate. `02-agent-home.md` and COORDINATION r2 are unchanged.

## 11A-P02-B1-R2-N1 — Batch recheck 02A–02B and gate D2 r3 implementation (`11A-P02-B1-R2`), 2026-12-03

**Identity.**
- Workflow implement-opus-reviewed-2_4; stage: batch recheck, round `11A-P02-B1-R2`; phase `11A-P02`.
- Reviewer: Fable 5.2 (`claude-fable-5-2`), the agent that ran `11A-P02-B1-R1`, `-D2-R1` and `-D2-R2`; effort is set
  by root and not observable from inside.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, base and HEAD `a5c98fb3`. Artifact digest
  `a7dd49487461e150542b331982043114a8e9ac4a8e2c61ea6cf1f1e8b7f430d4` (exclusion `plan/11-access-rules/phases/p02/docs`),
  recomputed at the start and before returning.
- Inputs `logs/11A-P02-B1-R2-inputs.sha256`: all six verify (TASK `a8d70f68…`, HANDOFF `84215977…`, COORDINATION r2
  `09892992…`, README `a7847939…`, `02-agent-home.md` `451d833c…`, evidence manifest `83c53845…`). No coordination
  notice targets p02. Evidence manifest validates with `--expect-artifact`.
- Decision under review: gate `11A-P02-D2` revision 3.

**Coverage.**
- Gate r3: read in full. The D2.2 line now gives users → company → agent → tenant → privacy row; the r3 additions
  to D2.3 and D2.5 match `11A-P02-D2-R2-S1`.
- D2 implementation, read in full: `memory/privacy.rs`; the table in the init migration (16957-16971); the diffs of
  `run_scopes.rs`, `memory/tenants.rs`, `memory/capture.rs`, `memory/mod.rs`, `application/memory/settings.rs`,
  `pages/company_memory.rs`, `routes/workflows/ui/memory.rs`; the schema allowlist in `persistence/mod.rs`.
- D2 tests, read in full: `memory_privacy_admission_tests.rs`; the two `memory_privacy_` tests in
  `memory_scope_proof_tests.rs`; the UI test in `authoring/memory_tests.rs`; the fixture changes
  (`knowledge_search_support.rs`, `memory_tool_tests.rs`).
- Corrections: `ChoiceAgents` through port, use case, SQL and the three call sites; `plan/units.rs` and its test;
  the grant assertions and S1 assertions in `department_agent_home_tests.rs`; the docs diffs of all five files and
  the `role_binding.rs` comment.
- Files changed since `11A-P02-B1-R1` were listed by modification time (35 files) and each is covered above or is a
  test rename already mapped in TASK.

**Checks run by me (fixture-isolated, artifact `a7dd4948…`).**
- `logs/11A-P02-B1-R2-reviewer-focused.txt`: filters `memory_privacy_ agent_home the_memory_provider_schema_is_gone
  memory_scope_ memory_tool memory_capture direct_binding principal_choices memory_settings room_roster`: 144 passed,
  0 failed, 1 ignored. All seven `memory_privacy_` tests and the schema allowlist test pass.
- `logs/11A-P02-B1-R2-reviewer-focused-2.txt`: filters `every_workspace_write room_ui blueprint department_ui_reads
  delegated_admin run_scope unit_archive`: 337 passed, 0 failed, 5 ignored. This adds the cross-origin write test
  that covers the new route through `WRITE_ROUTES`; it was not in the author's families.
- Not run by me: the full lib suite, clippy, fmt, the mutations (author's log read: M3 and M4 fail the right tests,
  sources restored).

**Criterion-to-assertion mapping (D2 r3).** Each row of "Gate D2 r3 → tests" opened and matched to an assertion:
setter cases through the handler (not enabled, three denials, saved, stale, blank, stored row); rows and context
(`write_unit: null`, preamble); private-session default to the person's principal with a delivered save; explicit
unit save refused with no delivery; base write row kept; desk run keeps its write; two agents; cleared again with
the earlier run unchanged; both race orders. A wrong implementation that read the setting before the company lock
fails the setter-first race; one that cleared the base row fails the base assertion; one that applied to desk runs
fails the desk assertion.

**Assumptions challenged.** That the desk-run assertion proves anything when the desk's unit is the agent's home:
it does, since the mutation is the clearing, not the unit. That "production route" in the mapping means the
router: it means the handler; the route's registration is covered by the write-route test I ran. That the page
agrees with itself after the new paragraph: it does not (`11A-P02-B1-R2-F1`).

**Not covered.** A captured exchange for a private agent; a real child of a private root; message-triggered and
conversation-native admissions' company lock; the page in a browser.

**Outcome.** **Changes required**: `11A-P02-B1-R2-F1` (low). Everything else requested is confirmed: gate D2 r3,
its implementation and mapping, `11A-P02-B1-R1-F1` to `-F5` and S1, `11A-P02-D2-R2-F1`, the schema allowlist.
Optional `11A-P02-B1-R2-S1`.

**Process and instruction feedback.** The corrections table by finding ID and the "Not proved" list made this round
direct. The inputs file uses paths relative to the docs directory without saying so; one line in TASK would save a
failed first check. Candidate instruction recorded in F1.

**Freshness.** Before returning: digest `a7dd49487461e150…f430d4` unchanged; all six pinned inputs verify.

## 11A-P02-B1-R3-N1 — Recheck of the `11A-P02-B1-R2-F1` correction (`11A-P02-B1-R3`), 2026-12-03

**Identity.** Workflow implement-opus-reviewed-2_4; stage: batch recheck, round `11A-P02-B1-R3`; phase `11A-P02`;
reviewer Fable 5.2 (`claude-fable-5-2`), the agent of the earlier rounds (effort set by root, not observable).
Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, base and HEAD `a5c98fb3`. Artifact
`ef7d0ba0f24f4cd74176cc701c2333fc4a825f37a48d52c50a472f777c78a7a8`, recomputed at the start and before returning.
Inputs `logs/11A-P02-B1-R3-inputs.sha256`: all six verify. Evidence manifest validates with `--expect-artifact`.
Gate `11A-P02-D2` revision 3, unchanged.

**Coverage.** Files newer than my R2 log, by modification time: exactly the five named in the request. Read each
change: `pages/company_memory.rs:156-162`, `authoring/memory_tests.rs:224-236`, `docs/workflow-operations.md:418-426`,
`application/memory/settings.rs:54-56`, `agent_history/capture.rs:1-3`. Searched `src` and `docs` for the old
statement ("the agent serves"): none left. Read TASK's correction section and checked its two ordering statements
against `workflow/management.rs:57-65`, `:123`, `admission.rs:34-40` and `native_mcp/mod.rs:87-101`.

**Check run by me.** `logs/11A-P02-B1-R3-reviewer-focused.txt`: filters `memory_tests memory_capture memory_privacy
company_memory every_workspace_write`: 27 passed, 0 failed, 1 ignored. Not run: full lib suite, fmt, clippy.

**Judgement.** The page text now matches `agent_history/capture.rs:52-57`. Its last clause ("or the agent's personal
memory when its memory is kept private") omits "outside a desk or room"; the privacy paragraph that follows on the
same page says it, so I raise nothing.

**Outcome.** **PASS** for artifact `ef7d0ba0…c78a7a8` and gate D2 r3. `11A-P02-B1-R2-F1` resolved; no actionable
finding of p02 is open. Carried forward, not findings: the full lib suite after the corrections (NOT EXERCISED,
the plan's final gate); the two declared proof gaps of `11A-P02-B1-R2-S1`; the user's open answer on the Builder.

**Process and instruction feedback.** None new.

**Freshness.** Before returning: digest `ef7d0ba0…c78a7a8` unchanged; six pinned inputs verify.

