# Plan 11 p02 — reviewer findings

Findings are appended; originals are not edited. Resolutions and corrections are appended below them.

## 11A-P02-D1-R1-F1 — D1.4 lets a unit's manager put an agent into the root without managing the root

- Kind: actionable. Severity: **medium**. Inspection against the requirement and the grant query.
- Requirement: 02A.2, "Moving an agent's home needs a person who manages the agent and manages the
  destination." D1.4 makes removal below the root a move to the root that "needs only management of that unit".
- Why it is not harmless: the gate argues that nobody gains authority over the agent. The agent itself gains.
  `ELIGIBLE` (`src/adapters/persistence/department_desks.rs:132-134`) grants every member of a desk's
  department `participate` and `view`, so an agent moved to the root receives those grants on every root desk.
  Today only the owner or a root admin can make an agent a root member (`department/root.rs`, "the owner, or a
  root admin for agents"). Under D1.4 a sub-unit manager configures an agent they manage, removes it, and it
  arrives at the root with their prompt and tools and with root desk grants.
- The delete case is different and fine: deleting a unit belongs to whoever manages its parent, so the
  destination's manager acts.
- Suggested change: refuse removal of an agent's home everywhere, with the root's message ("an agent always has
  a home; move it or delete it"), or require root management for the move to the root. Either keeps 02A.2
  without an exception. Blueprint `RemoveMember` for an agent (D1.9) then needs the same answer.

## 11A-P02-D1-R1-F2 — D1.2 writes the home where the code holds only a shared company lock, and with D1.3(a) it refuses a delegated manager's own creation

- Kind: actionable. Severity: **medium**. Inspection.
- Lock: `create_agent_principal_on` (`src/adapters/persistence/participant.rs:463-476`) takes the company row
  `FOR SHARE`. It runs on the message path (`thread/message.rs:336`, `resolve_author`) for every agent-authored
  message. The Trace's own claim is that placement writes hold the company row `FOR NO KEY UPDATE`, lock the
  department and the principal, and sync desk grants. A membership insert inside this function does none of
  that on the message path, and in a transaction that later needs the write lock it is a shared-to-exclusive
  upgrade that two concurrent callers can deadlock on.
- Grants: D1.2 does not say whether the root home row syncs the root's desk grants. Without a sync the row and
  `channel_principal_grants` disagree until some later sync; with one, every new unplaced agent gains root desk
  grants, which is a behaviour change the gate should state.
- Creation with a unit: `create` in `company_agent.rs:145-181` authorizes the destination
  (`placement_target`), creates the principal, then `prepare_new_agent_placement_on`
  (`department/placement.rs:73-100`) inserts the membership directly. Under D1.2 the principal already has a
  root home, so that insert violates D1.1; and if it becomes a D1.3 move, D1.3(a) asks
  `agent_management_role(actor, agent)` while the home is the root, which a unit lead does not have. A lead
  creating an agent in their own unit, which works today (`delegated_agent_management_`, the delegated
  builder), would get `NotFound`. The same applies to a library copy and the provisioning builder.
- Suggested change: write the home once, in the creation transaction that already holds the write lock, at the
  chosen unit or at the root when none is chosen, with today's authority (management of the destination;
  root management for no unit). Leave `create_agent_principal_on` as an upsert; in production the principal is
  created with the agent, so `resolve_author` never needs to create a home. Say whether the root home syncs
  grants. Add to the verification plan: a unit lead creates an agent in their unit; the same through the
  provisioning builder.

## 11A-P02-D1-R1-S1 — Optional notes

- Kind: optional.
- D1.9 refuses a role for an agent whose home is outside the target for every applier. 02A.2 allows it when
  the actor manages the agent, and apply rechecks that through D1.3(a). The stricter rule means a goal unit led
  by an agent homed in its office (the plan's own example) cannot be recreated from its own export by anyone,
  the owner included. The preview's `permitted` mark could carry the rule instead of a refusal. Either choice
  is coherent; say which in the docs.
- D1.5 to D1.7 read consistently with each other and with the callers I checked: both callers of the run-scope
  capture pass an agent principal; a missing or archived home gives root management and no reach, as 02A.4
  asks. D1.7 means a lead agent homed elsewhere no longer inherits its goal unit when run without a desk;
  that follows from 02A.5 and is worth one sentence in the docs.
- D1.8 calls `agent_management_role` per listed agent; bounded by the picker's limit.

## Resolutions at `11A-P02-D1-R2` (gate revision 2)

- `11A-P02-D1-R1-F1`: **closed**. D1.4 refuses removing an agent's membership everywhere, so leaving a unit is
  only a move and a move needs the destination's manager, which is 02A.2. Unit deletion still moves agents to
  the parent, whose manager is the one deleting. D1.9 refuses a document that drops an agent from a stated list
  without placing it elsewhere.
- `11A-P02-D1-R1-F2`: **closed**. D1.2 writes the home only in `insert_company_agent_identity_on`, which
  exists at `company_agent.rs:136`, runs after the placement target is authorized and under the write lock,
  and covers the three placement kinds (`Unplaced`, `Complete`, `Deferred`, `company_agent.rs:39-49`).
  `create_agent_principal_on` stays an upsert. The root home syncs the root's grants, and the gate states the
  consequence and who may cause it. D1.3(a) now passes a creation because the home is the chosen unit before
  any later placement write; the verification plan adds the unit lead's creation, direct and through the
  provisioning builder.
- `11A-P02-D1-R1-S1`: taken. `Authority::All` and `Authority::Agent` exist (`operation.rs:68-81`), so the
  step authority is expressible without a new type.

## 11A-P02-D1-R2-S1 — Optional note

- Kind: optional. With removal refused, the page controls and routes that remove an agent from a unit or from
  the root (`department/root.rs` agent branch) now always answer `BadRequest`. Hide or relabel the control for
  agent rows, or the page offers an action that cannot succeed. Plan 10 tests that plan `RemoveMember` for an
  agent need the same update the gate lists for fixtures.

---

# Batch review `11A-P02-B1-R1` (02A–02B), 2026-12-02

Context for every finding below: workflow implement-opus-reviewed-2_4; task record [TASK.md](TASK.md), review
record [REVIEW.md](REVIEW.md); batch B1 (02A–02B), stage batch review, round note `11A-P02-B1-R1-N1`; reviewer
Fable 5.2 (`claude-fable-5-2`, fresh agent for this round); phase `11A-P02`; worktree
`/Users/mac02/orca/workspaces/openbot/plan08_ph1`; reviewed at HEAD `a5c98fb3` + working tree, artifact digest
`b5c6721caf5798316aabf2f1fa9244643a6c68607e77dc647c67d206c47ff76f` (exclusion `plan/11-access-rules/phases/p02/docs`).

## 11A-P02-B1-R1-F1 — The room pickers share `principal_choices`, so 02B silently narrowed who can be put on a room's roster

- **Classification:** actionable defect · **medium** · requirements / contract impact (unaccounted consumer).
- **Evidence:**
  - `DepartmentUseCases::principal_choices` (`src/application/use_cases/department.rs:658`) has three callers: the
    department page (`src/adapters/http/routes/ui_departments.rs:154`), the room settings page
    (`src/adapters/http/routes/ui_rooms.rs:171-174`, the "add member" candidates) and the room create page
    (`ui_rooms.rs:353-356`, the roster checkboxes in `pages/room_settings.rs:230-246`).
  - After this batch `principals` (`src/adapters/persistence/department.rs:1135-1151`) lists an agent only when
    `agent_management_role(actor, …)` is not NULL. A unit head creating or editing a room therefore no longer sees
    any agent homed outside the units they manage; the roster form is a checkbox/select list, so the UI cannot name
    one.
  - Required: 02B changes the picker for **adding members and leads to a unit**. The README lists under "What does
    not change": "Rooms from 09: the roster stays explicit". `docs/rooms.md:34-35` still says "Any current person
    or agent of the company may be a member, from any department", and the roster write (`POST …/rooms/{room}/members`)
    still accepts any company agent, so page and API now disagree.
  - TASK.md's Trace, gate D1.8, "Affected contracts" and verification mapping name only the department picker;
    no test covers the room pickers' agent list (`agent_home_picker_offers_managed_agents_only` calls the use case as a
    department manager only).
- **Impact:** a plan-09 feature whose purpose is to put agents of several units in one thread loses that ability in
  the product UI for every non-root manager, without a decision, a doc change or a test.
- **Required:** account for this consumer. Either the room pickers keep a company-wide agent list (a separate
  read or a parameter; the department picker stays narrowed), or the narrowing is recorded as intended with the
  user's/plan's basis, `docs/rooms.md` corrected and a test for the room pickers. Add the consumer to TASK's
  contract impact either way.
- **Instruction lesson:** observation — the gate's "Affected contracts" listed the port signature but not the use
  case's callers. Candidate (scope: verification-contracts "Contract impact"): when a shared read is narrowed, list
  every caller of the use case that wraps it (`trail callers`), not only the port's implementers. Cause otherwise
  unknown.
- **Resolution history:** 2026-12-02 open. 2026-12-03 **resolved** at `11A-P02-B1-R2` (artifact `a7dd4948…`): `ChoiceAgents { Managed, All }` on `principals`/`principal_choices`; the two room pickers pass `All` (`ui_rooms.rs:173-177`, `:360-364`), placement passes `Managed` (`ui_departments.rs:155`); `agent_home_picker_offers_managed_agents_only` asserts both (reviewer run: ok).

## 11A-P02-B1-R1-F2 — Every agent created without a unit now writes and captures memory into the root namespace by default; the docs say the opposite and no record accepts it

- **Classification:** actionable defect · **medium** · requirements / data flow (a consequence of the gated
  decisions D1.2 + D1.7 and of 02A.1 + 02A.5, not an implementation error) and documentation.
- **Evidence:**
  - A desk-less run's chain comes from `workflow_target_departments` (`workflow/run_scopes.rs:95-106`); its
    `write_unit` is the chain's first unit (`application/workflow/scopes.rs:118`). `MemorySaveTarget::Default` picks
    the unit scope before the personal one (`application/workflow/memory_tools/ports.rs:124`). The automatic thread
    capture uses the same default (`workflow/agent_history/capture.rs:52-57`).
  - Before: an unplaced agent had no placement, so the chain was empty, the preamble said "Memory write scope:
    personal", and saves and captures of its direct threads went to its own namespace. Now it is homed at the root,
    so the chain is `[root]`: the updated assertion in `workflow/memory_scope_proof_tests.rs:145-155` expects
    "Memory write scope: unit:workflow-tests" and `write_unit: "workflow-tests"`, and four memory tool tests had to
    add `"scope":"personal"` to keep saving personally.
  - The root namespace is read by every run of the company (the root is every unit's ancestor). So the remembered
    facts and captured direct-thread exchanges of every agent created without a unit (onboarding's second agent,
    library copies made at the root, the provisioning builder without a department) move from private to
    company-wide readable, within level.
  - `docs/agent-authoring.md:116-118` still says "A deskless run uses the agent's single unambiguous department
    placement when there is one. Otherwise it reads only the root, gains no lead direct-child reads, and its default
    write is personal." 02A.5 says this sentence's rule is replaced.
  - TASK.md records the change only under "Fixture changes" (memory tool tests) and "Not proved" (the unreachable
    refusal). Neither the plan text, the gate (D1.2 names desk grants only) nor the verification mapping states that
    the default memory write and capture scope of unplaced agents changes.
  - Same cause, second consequence: the Agent Builder copy made at onboarding or copied without a unit used to
    have no run unit and so "can read and plan nothing until it is placed" (the plan-10 rule cited as "D1.2, D1.8" at `blueprint_tool_runtime_tests.rs:671`;
    `docs/blueprints.md:398-401`). Homed at the root, its run unit is the root and it reads, plans and proposes
    for every unit its person manages. Bounded by that person's authority and the approval step, but it is a
    change to plan 10's contract that no record names (the doc lines are in F3).
- **Impact:** a data-sharing change on the default creation path that the user's ruling on proposal 2 does not
  spell out; README proposal 8 moves direct threads toward "participants and the owner".
- **Required:** (1) record both consequences in TASK as contract impacts with an explicit disposition — the user's
  confirmation, or a recorded agreed reading of 02A.1/02A.5 that covers them — or keep `personal` as the default
  write for a root-homed desk-less run if it is not intended; (2) correct `docs/agent-authoring.md:116-118` and
  state the rule where `docs/departments.md` describes the home.
- **Instruction lesson:** hypothesis — fixture edits that change an asserted production string ("Memory write scope:
  personal" → "unit:…") were classified as fixture parity. Candidate (scope: workflow step 1, verification mapping):
  when an existing assertion's expected production value is edited, list it as a behaviour change with its
  criterion, not under fixture changes.
- **Resolution history:** 2026-12-02 open. 2026-12-03 **resolved** at `11A-P02-B1-R2`: the user's decision is recorded in `plan/11-access-rules/README.md` ("Rulings on the agent home's consequences") and implemented as gate `11A-P02-D2` r3; docs agree. Residual, recorded there and in TASK: the Builder half is the recommended option, with the user's answer still open. It must be put to the user again before the plan closes.

## 11A-P02-B1-R1-F3 — Documentation still describes the placement rules this batch replaced

- **Classification:** actionable defect · **low** · documentation.
- **Evidence (each contradicts the implemented behaviour):**
  - `docs/blueprints.md:398-401` and `docs/agent-builder-context.md:39`: "A Builder copy that is not placed in a
    department (copied from the library without one, or made at onboarding) can read and plan nothing until it is
    placed." Such a copy is now homed at the root, the root is its run's own unit
    (`provisioning_blueprint_tools.rs:159-172` reads the run's own write scope), and it reads and plans the whole
    tree its person manages. `blueprint_tool_refuses_outside_the_run_unit_and_asks_no_one` still passes because it
    uses a company-associated run (`RunAssociation::Company`), which no agent creation path produces; name that
    stand-in limit in TASK.
  - `docs/departments.md:362-363`: "must belong to one of its departments or an ancestor (the root when it is in
    none)". Reach is now the active home and active role units; an agent whose home is archived reaches nothing,
    the root included, so its publication and admission are refused until it is moved.
  - `docs/departments.md:524-525`: "An agent placed only in archived departments is managed by the root's managers"
    — it is the home that decides, whatever roles it holds in active units.
  - `docs/departments.md:533-535`: "a restore is refused when it would place such an agent in two. Deactivate the
    binding first, as for removing the agent." Neither can happen any more
    (`unit_archive_rechecks_direct_role_bindings_on_archive_and_restore` was rewritten accordingly).
  - `docs/agent-authoring.md:116-118` (see F2).
  - Code comment `src/adapters/persistence/workflow/role_binding.rs:141-142`: "role assignments also place an
    agent" is no longer true.
- **Required:** correct these passages.
- **Instruction lesson:** candidate (scope: this plan's docs step): search `docs/` for the replaced rule's wording
  ("placed", "placement", "in none", "unambiguous") rather than editing only the two documents the gate named.
  Supported by this finding only.
- **Resolution history:** 2026-12-02 open. 2026-12-03 **resolved** at `11A-P02-B1-R2`: every cited passage is rewritten (`docs/blueprints.md`, `docs/agent-builder-context.md`, `docs/departments.md`, `docs/agent-authoring.md`, the `role_binding.rs` comment). One page text the same correction should have reached is raised as `11A-P02-B1-R2-F1`.

## 11A-P02-B1-R1-F4 — Blueprint: a unit created with an existing agent as lead carries no agent authority, and no test asserts the authority of any role step

- **Classification:** actionable defect · **low** · correctness against gate D1.9 (implementation, not the gate) and
  verification.
- **Evidence:**
  - Gate D1.9 (r2): "an `AddMember` or role step naming an existing agent carries `Authority::All([…,
    Authority::Agent(agent)])`", with the example "A goal unit led by an agent homed in its office can be
    re-created by someone who manages that office."
  - Re-creating a unit is `Operation::CreateUnit(NewUnit { lead, … })`: an existing lead is carried by the create
    (`src/application/blueprint/plan/units.rs:193-231`; `roles.rs:76` skips the separate `AssignRole` "the
    create-with-lead already carries it"). That step is pushed with `Authority::Unit(parent.unit.clone())` only.
    `placing` is applied at `units.rs:414` (AddMember) and `roles.rs:225` (AssignRole) and nowhere else.
  - Effect: the preview marks the create as permitted for a viewer who manages the parent but not the agent; apply
    then refuses inside `create_department_with_id_on` → `assign_department_role_on` → `write_placement_on` with
    "Principal not found in this company." The authority is part of the digested plan, so the plan a reviewer
    approves states the wrong requirement.
  - Verification: the gate's plan promised `agent_home_blueprint_` cases for "an outside agent's step authority,
    roundtrip". `agent_home_blueprint_one_home_moves_and_refusals` asserts the authority of the `AddMember` step
    only. `Authority::Agent`/`Authority::All` appear in no other test (`grep` over the blueprint tests), so removing
    `placing` from `roles.rs:225` would fail nothing. The roundtrip is covered indirectly by the `launch` fixture
    (its lead `worker` is homed at the root) in the existing `blueprint_` journeys, not by a named case.
- **Required:** carry `Authority::Agent` on a `CreateUnit` whose lead is an existing agent; assert the authority and
  `permitted` for an `AssignRole` and for a `CreateUnit` naming an agent homed outside the target.
- **Instruction lesson:** observation — the gate's verification plan listed five cases for the test and the test has
  three; the mapping row restated the three. Candidate (scope: verification-contracts "Acceptance mapping"): when
  the gate enumerates cases for a named test, the mapping lists each case with its assertion or an explicit gap.
- **Resolution history:** 2026-12-02 open. 2026-12-03 **resolved** at `11A-P02-B1-R2`: `plan/units.rs:231-238` wraps the create's authority with `placing`; `agent_home_blueprint_role_and_created_lead_carry_the_agents_authority` asserts the role step and the create (`All([Unit, Agent])`, not permitted without the agent's home); mutation M3 fails it.

## 11A-P02-B1-R1-F5 — No assertion shows that a move or a re-home re-derives desk grants

- **Classification:** actionable defect · **low** · verification gap (inspection found the code present).
- **Evidence:**
  - Gate D1.3(b): "grants are synced for both units"; D1.4: deletion "syncs the parent's grants". The code does so
    (`department.rs:555-571`, `department/lifecycle.rs:386-389`).
  - The mapping row for D1.3(b) cites membership rows and one history entry. `department_agent_home_tests.rs` never
    reads `channel_principal_grants`, and no changed test asserts that an agent that left a unit lost
    `participate`/`view` on that unit's desks, or gained the parent's after its home was deleted. The existing
    `access_mode_grants_` tests (`department_desks_tests.rs:270-310`) show the gain in the unit an agent joins, now
    a move from the root, but none reads the root's desks afterwards. Dropping `left` from the sync list would
    leave an agent with access to every desk of its former home and, by inspection of the diff and of those tests,
    fail no test (not confirmed by a mutation run: B may not edit source).
- **Required:** assert in `agent_home_` that after a move the old home's desk grants for the agent are gone, and
  that after the home's deletion the parent's exist.
- **Instruction lesson:** none beyond the verification-contract rule that inspection does not fulfil a behavioural
  obligation; cause unknown.
- **Resolution history:** 2026-12-02 open. 2026-12-03 **resolved** at `11A-P02-B1-R2`: `department_agent_home_tests.rs:219-235` (gain at the new home, revocation at the old) and `:275-293` (re-home on deletion grants the parent's desk).

## 11A-P02-B1-R1-S1 — Optional notes

- **Classification:** optional suggestions; none blocks acceptance.
- Lock order on onboarding. Each unplaced creation now ends with a root grant sync
  (`company_agent.rs:105-115`), which takes the root desks' gates. Onboarding creates several agents and then
  places the first (`onboarding.rs:143-162`), so root gates are held across the later creations and the final
  sync asks for the department's gates while holding the root's. `channel_gate.rs:58-61` asks a multi-channel
  writer to take its gates in one call, and the comments at `onboarding.rs:156-159` and `company_agent.rs:5-9` say
  the gates come last. On a first run the department's desk is new and nothing else can hold its gate; a
  resubmission that creates another agent beside an existing department has a narrow window against an inbound
  message routed to both desks (the shape of `01DEP-P03-B1-F1`). Consider deferring the root sync to onboarding's
  end, or record the exception beside the lock-order notes.
- A unit deletion's re-home (`lifecycle.rs:401-433`) writes no `MemberAdded` in the parent's history, so an agent
  appears in a unit with no administration entry. TASK records this as chosen; one entry would keep the trail whole.
- `remove_department_member_on` answers `BadRequest` for any agent before it checks membership
  (`department.rs:596-599`), where a non-member used to get `NotFound`.
- The member picker moves an agent out of its home with no cue on the page; a "moves from <unit>" hint would help.
- `agent_home_one_membership_from_creation_and_moves` checks two refusals with `.is_err()` only; the takeover test
  exercises publish but not a draft edit (covered by `manages_agent(...) == None` over the shared predicate).
- `logs/11A-P02-B1-R1-inputs.sha256` pins TASK.md `a68c1a41…` and HANDOFF.md `9222bbbc…`; both files were edited
  after the pin (now `d3c05357…`, `23090720…`). Re-pin when a record changes after the freeze.
- **Resolution history (S1):** 2026-12-03 at `11A-P02-B1-R2`: the stray and outside refusals are asserted as `NotFound`, and deleting a unit under an archived parent as `Conflict` (`department_agent_home_tests.rs:211`, `:256`, `:370`). The other notes stay optional.

---

# Gate review `11A-P02-D2-R1` (decision `11A-P02-D2` revision 1, private memory per agent), 2026-12-02

Context for every finding below: workflow implement-opus-reviewed-2_4; [TASK.md](TASK.md) section "Gate 11A-P02-D2
(revision 1)" (the text as reviewed is retained at `logs/11A-P02-D2-r1-decision-as-reviewed.md`, sha256
`ac9ddeeb…`); [REVIEW.md](REVIEW.md); stage architecture gate, round note `11A-P02-D2-R1-N1`; reviewer Fable 5.2
(`claude-fable-5-2`), the same agent as `11A-P02-B1-R1`; phase `11A-P02`; worktree
`/Users/mac02/orca/workspaces/openbot/plan08_ph1`; HEAD `a5c98fb3`. No D2 code exists; the working tree is being
corrected for F1 and F3–F5 meanwhile and was read only for the functions the decision names. Each finding is a
defect in the decision text, not in an implementation.

## 11A-P02-D2-R1-F1 — "Applies to every run, desk runs included" turns a unit's desk and room threads into memory the agent carries into every other unit

- **Classification:** actionable defect · **medium** · architecture / data flow (gated decision D2.3).
- **Evidence:**
  - With the setting on, D2.3 removes the acting agent's unit `write` row in every run. `MemorySaveTarget::Default`
    then resolves to the first writable principal scope (`application/workflow/memory_tools/ports.rs:109-127`), for
    the memory tool (`workflow/memory_tool_checkpoint.rs:661-664`) and for automatic thread capture
    (`workflow/agent_history/capture.rs:52-57`, any conversation of kind `thread`: a desk's and a room's threads as
    well as the agent's direct ones).
  - Every run of an agent gets its personal scope (`workflow/run_scopes.rs` `capture_agent_on` ends with
    `insert_personal_on`), and recall and the memory tools read every eligible scope
    (`workflow/agent_history/recall.rs:228-254`, `memory_tool_checkpoint.rs:187-262`). So what lands in the personal
    namespace is read by that agent wherever it runs: another unit's room, a unit it leads, its own direct threads.
  - Under D1 a desk run or a room turn writes and captures into the desk's or room's unit, which only runs at or
    below that unit read. With D2 on, the same captures leave the unit with the agent, bounded by level only.
    README decision 1 ("agents cooperate across units by asking, never by reach") is the rule this plan is built
    on, and the label "private" suggests the opposite direction.
  - The user's decision as recorded concerns F2: the home case (desk-less runs of an agent homed at the root). It
    does not say the setting also redirects what an agent captures on other units' desks and rooms.
- **Required:** choose and state one: (a) the setting affects only runs whose write unit is the agent's own home
  (desk-less runs), leaving desk and room runs writing to their unit; or (b) keep "every run", state this
  consequence in D2.3 and in the UI wording, and record the user's confirmation of it. Add the matching case to
  D2.6 (a desk or room run of a private agent: where the default save and the capture go).
- **Instruction lesson:** hypothesis — the decision analysed where writes stop going, not who reads the place they
  go instead. Candidate (scope: architecture-gate text for a data-routing change): for each redirected write, name
  the readers of the new destination. Supported by this finding only.
- **Resolution history:** 2026-12-02 open. 2026-12-03 **resolved** by decision revision 2 (`11A-P02-D2-R2`): D2.3 limits the setting to runs with no desk (`desk.is_none()`); a room turn passes the room as its desk (`application/workflow/room_turns.rs:242`); D2.6 has the desk-run case.

## 11A-P02-D2-R1-F2 — The consumer list of the frozen write scope is incomplete: a workflow `memory.save` step on `unit: own` does not follow

- **Classification:** actionable defect · **low** · architecture (contract impact of D2.3).
- **Evidence:**
  - Three producers write memory: the memory tool (`memory_tool_checkpoint.rs:679`), thread capture
    (`agent_history/capture.rs:70`) and the workflow memory step (`workflow/memory_steps.rs:377`).
  - The first two read the acting agent's rows (`eligible_on` → `rows_on(…, Some(principal))`) and follow D2.3, as
    do the preamble (`agent_history/preparation.rs:261` → `run_scopes::context_on`) and the capture-target
    readiness check (`agent_history/recall.rs:183-195`, not named in the gate).
  - The step resolves `scope: {unit: own}` from the **base** rows (`memory_steps.rs:84-106`,
    `rows_on(…, None)`), whose `write` row D2.3 leaves in place. A procedure with such a step keeps saving a
    private agent's run to the unit. D2.3 says "everything else follows from the frozen scopes" and "applies to
    every run of the agent".
  - Checked and unaffected, because they also read only the base rows: unit budgets (`unit_budgets.rs:213`), model
    usage attribution (`attribute_model_usage`), the goal roll-up (`department/goal_rollup.rs:55`), resource reach
    (`workflow/resources.rs:152`) and the Builder's run unit (`provisioning_blueprint_tools.rs:164`). This is the
    invariant that makes D2.3 safe and the gate does not state it.
- **Required:** state in D2.3 that the base rows (`acting_principal_id IS NULL`) are never changed and list their
  readers; give the workflow step an explicit disposition (it is the procedure's stated scope and stays, or it is
  refused for a private agent); add a D2.6 case that a private agent's run keeps its base write row and its
  usage/budget unit.
- **Instruction lesson:** none new; verification-contracts "Contract impact" already asks for every producer and
  consumer. Cause unknown.
- **Resolution history:** 2026-12-02 open. 2026-12-03 **resolved** by revision 2: D2.3a states the base-row invariant, lists the readers and gives the workflow step its disposition; D2.6 asserts the base write row.

## 11A-P02-D2-R1-F3 — The decision leaves out when the setting takes effect, what it does not undo, the private-session case, the documents, and three checks

- **Classification:** actionable defect · **low** · architecture / verification plan.
- **Evidence and required additions:**
  - *Timing.* D2.3: "A change applies to runs admitted after it commits." Child runs copy their parent's sealed
    rows and a native call copies its source run's harness projection (`run_scopes.rs` `copy_child_on`, `native_on`;
    `guard_workflow_scope_seal` enforces exact copies). Say that retries, children and native continuations keep
    the value their root was admitted with.
  - *Concurrency.* "A run being admitted concurrently sees either value" is true but unanchored. The setter holds
    the company row `FOR NO KEY UPDATE` (`tenants::lock_authority` → `authorize_person_with_locks`), and an
    admission holds it `FOR SHARE` from its first scope row (`guard_workflow_scope_row`), which both callers of
    `capture_agent_on` insert before it runs. So the unlocked read is serialized by the company row. State that as
    the reason no lock is needed, name the new table's place in the lock order of `memory/tenants.rs:3-6` (after
    `memory_tenants`), and plan a competing test (setter against admission, both orders), as root `AGENTS.md` asks
    for a new concurrency claim.
  - *Existing content.* Facts and captures already in the unit or root namespace stay there and stay readable after
    the switch; switching back leaves private facts in the personal namespace. F2 was raised about captures already
    made, so the gate and the page text should say the setting moves nothing.
  - *Private session.* When a person's private scope is present the agent's own personal scope is not writable
    (`memory_tool_checkpoint.rs:217`), so the default resolves to the person's private namespace, not "the agent's
    personal namespace" as D2.6 words it.
  - *Documents.* No docs item. `docs/agent-authoring.md:138-139` ("An omitted scope writes to the local unit,
    falling back to personal only when no local unit is resolved") and the memory settings description need the
    setting; the user's decision itself is recorded only in TASK.md and belongs in the plan document beside the
    rulings.
  - *D2.6 gaps.* No case for a multi-agent run where one agent is private and another is not (rows are per acting
    agent); none for a child run inheriting the value; none for the page's bound.
- **Instruction lesson:** none; cause unknown.
- **Resolution history:** 2026-12-02 open. 2026-12-03 **resolved** by revision 2 (D2.5 inheritance, concurrency, existing content; D2.6 two agents, child run, competing test; D2.7 docs and README). The lock order it added is wrong: see `11A-P02-D2-R2-F1`. The private-session wording is carried as a note in `11A-P02-D2-R2-S1`.

## 11A-P02-D2-R1-S1 — Optional notes

- **Classification:** optional suggestions.
- The settings list is bounded at 100 agents (`MAX_CAPTURE_AGENTS`). That is safe for capture, which is off by
  default; privacy defaults to shared, so an agent beyond the list cannot be made private from the page.
- The row needs a tenant row (FK and `BadRequest("Memory is not enabled")`), so privacy cannot be chosen before
  memory is first enabled; shared writes can start in between. Consider allowing the setting without a tenant, or
  say so on the page.
- Only the owner or an admin sets it, while the home's manager manages the agent (02A.3). Coherent as "company
  memory policy"; one sentence in `docs/departments.md` would stop the two rules reading as a contradiction.
- "Private" reads as "nobody else sees it"; what the setting does is "kept in the agent's own memory". Word the
  form after whichever option F1 settles.
- The Builder half of `11A-P02-B1-R1-F2` rests on a recommended option the user has not answered. That is a
  disposition, not a confirmation; B1-R2 will check that TASK records it as such.
- **Resolution history (S1):** 2026-12-03 revision 2 took the label, the list bound, the who-sets-it sentence and the
  Builder disposition. Not taken: setting privacy before a tenant exists (the author's choice; it stays an optional
  note).

---

# Gate recheck `11A-P02-D2-R2` (decision `11A-P02-D2` revision 2), 2026-12-03

Context: workflow implement-opus-reviewed-2_4; [TASK.md](TASK.md) section "Gate 11A-P02-D2 (revision 2)", retained as
`logs/11A-P02-D2-r2-decision-as-reviewed.md` (sha256 `280f44ff…`); [REVIEW.md](REVIEW.md); round note
`11A-P02-D2-R2-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), the same agent as `11A-P02-D2-R1`; phase `11A-P02`;
worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; HEAD `a5c98fb3`. No D2 code exists. Rechecked by finding
ID above; one new finding in text that revision 2 added.

## 11A-P02-D2-R2-F1 — D2.2 states the setter's lock order as company → tenant → agent, the reverse of the order it cites

- **Classification:** actionable defect · **low** · architecture (lock order in a gated decision; new in revision 2).
- **Evidence:**
  - D2.2: "Lock order: company → tenant (`FOR SHARE`) → agent (`FOR SHARE`) → privacy row (`FOR UPDATE`), the
    `memory/tenants.rs` order".
  - The shared order is agent before tenant: `memory/tenants.rs:3-4` ("users → company → membership/principal →
    agent → `memory_tenants` → …") and `memory/capture.rs:3-4`. `set_capture_on`, which D2.2 says the setter is
    shaped like, locks the agent at `capture.rs:115-120` and the tenant at `:121-126`.
  - No deadlock is shown today: the tenant `FOR UPDATE` sites (`tenants.rs:49` under the company lock,
    `lifecycle.rs:144` and `:506`) take no agent lock afterwards. The defect is that the text contradicts the order
    it names, so an implementation that follows the sentence breaks the documented rule for every memory path.
- **Required:** write D2.2 as users → company (`FOR NO KEY UPDATE`) → agent (`FOR SHARE`) → tenant (`FOR SHARE`) →
  privacy row (`FOR UPDATE`), and add `memory_agent_privacy` beside `memory_agent_capture` in the two header
  comments when the code lands.
- **Instruction lesson:** none; a transcription slip. Cause unknown.
- **Resolution history:** 2026-12-03 open. 2026-12-03 **resolved** by decision revision 3 (confirmed at `11A-P02-B1-R2`): D2.2 reads users → company → agent → tenant → privacy row; `memory/privacy.rs:65-84` locks in that order and both header comments name the table.

## 11A-P02-D2-R2-S1 — Optional notes on revision 2

- **Classification:** optional suggestions.
- *Private session.* In a person's private session the agent's own personal scope is not writable
  (`workflow/memory_tool_checkpoint.rs:211-224`), so for a private agent the tool's default save goes to the
  **person's** private memory there, where under D1 it goes to the home unit. D2.3 says only "resolves to personal"
  and names private-session capture. One clause in D2.3 and in `docs/agent-authoring.md` would make the D2.6
  wording ("the agent's personal namespace") read as the thread-run case it is.
- *What "the agent's own memory" reaches.* The personal namespace is in every run of the agent, desk and room runs
  in other units included. That is what personal memory already was before plan 11; the doc sentence for the
  setting should say it, since "shared with its home" stays inside the home's chain and this does not.
- *Concurrency wording.* "Admission holds it `FOR SHARE` from its first scope row" is the weakest case. A run with
  no base rows (no desk, no target) reads the setting before any scope row; there the earlier authority lock
  (`admission.rs:33-49`) is what serializes it. Say "holds the company row before the read" and let the competing
  test use whichever admission path is easiest. "The value that committed first" reads oddly for the
  admission-first order: the run keeps the value from before the change.
- *Existing content.* D2.5 says the setting moves nothing; the page or `docs/workflow-operations.md` should say it
  too, as capture's text does for "switching capture off".

---

# Batch recheck `11A-P02-B1-R2` (02A–02B corrections and gate D2 r3 implementation), 2026-12-03

Context: workflow implement-opus-reviewed-2_4; [TASK.md](TASK.md) (`a8d70f68…`), sections "Gate 11A-P02-D2 (revision
3)", "Corrections …", "Gate D2 r3 → tests", "Checks (B1-R2)"; [REVIEW.md](REVIEW.md); round note
`11A-P02-B1-R2-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), the same agent as the earlier rounds; phase `11A-P02`;
worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; base and HEAD `a5c98fb3`; artifact digest
`a7dd49487461e150542b331982043114a8e9ac4a8e2c61ea6cf1f1e8b7f430d4`.

## 11A-P02-B1-R2-F1 — The memory page still says thread capture goes "into the agent's own memory … in any channel the agent serves", beside the new text that says otherwise

- **Classification:** actionable defect · **low** · documentation / user-facing text (collateral of the D2 UI and of
  the `docs/workflow-operations.md` correction).
- **Evidence:**
  - `src/adapters/http/pages/company_memory.rs:157-162` (`THREAD_CAPTURE_TEXT`): "Thread capture turns every completed
    exchange of the agent in a channel thread into the agent's own memory … any reader cleared to that level, in any
    channel the agent serves, can recall them". It is printed on the page (`:197`) and again as the confirmation when
    an owner turns thread capture on (`routes/workflows/ui/memory.rs:66`), and pinned by
    `authoring/memory_tests.rs:232`.
  - Thread capture writes where the default save does (`workflow/agent_history/capture.rs:52-57`): the desk's or
    room's department, the home outside a desk, personal memory only for a private agent outside a desk.
  - This batch corrected the same sentence in `docs/workflow-operations.md` ("lands where the agent's default save
    would: the desk's department") and put `PRIVACY_TEXT` in the next paragraph of the same page
    (`company_memory.rs:265-269`): "Outside a desk or room, an agent saves and captures to its home department's
    memory … Desks and rooms always write to their own department." The setting's two values are "shared with its
    home department" and "kept in the agent's own memory". So the page now states, two sentences apart, that thread
    captures always go to the agent's own memory and that they go there only when the setting says so.
  - The text an owner confirms when enabling thread capture is therefore the one statement on the page that is
    wrong about who can recall the captures.
  - Smaller, same cause: the corrected doc sentence names only desks ("in a desk thread … the desk's department");
    rooms and the agent's direct threads are captured too. Two code comments repeat the old target
    (`application/memory/settings.rs:54-55`, `agent_history/capture.rs:3`).
- **Required:** reword `THREAD_CAPTURE_TEXT` to the rule the code follows (captured into the memory the agent's
  default save uses: the desk's or room's department, outside them the agent's home, or its own memory when kept
  there; readable by runs that read that memory, at the thread's lowest-reader level), update the pinned assertion,
  and bring the doc sentence and the two comments into line. If the page text is to wait for another phase, record
  that as a disposition with an owner instead; I will accept either.
- **Instruction lesson:** hypothesis — the docs were corrected from a list of stale passages, and user-facing
  strings in code were not on the list. Candidate (scope: documentation corrections in this repository): when a
  behaviour statement is corrected in `docs/`, search page constants and confirmation messages for the same
  statement. Supported by this finding only.
- **Resolution history:** 2026-12-03 open. 2026-12-03 **resolved** at `11A-P02-B1-R3` (artifact `ef7d0ba0…`): `THREAD_CAPTURE_TEXT` (`pages/company_memory.rs:156-162`) states the default-save rule and its readers; the pinned assertion follows (`authoring/memory_tests.rs:232`); `docs/workflow-operations.md:420-424` names desk, room and direct threads and the three targets; both comments corrected. No statement of the old target remains in `src` or `docs`.

## 11A-P02-B1-R2-S1 — Optional notes and declared gaps

- **Classification:** optional suggestions; none blocks.
- *Declared, accepted.* No test runs a captured exchange for a private agent's direct thread, which is the case the
  user decided; the target is asserted through `memory_write_scope(eligible_on(…))`, the call `capture.rs` and
  `recall.rs` make. No test copies a private root's tuples into a real child; the generic copy test is cited. Both
  are stated under "Not proved" in TASK. A captured-exchange case would be the more convincing proof if the capture
  e2e fixture can take a home-addressed thread cheaply.
- *Declared, not yet run.* The full lib suite after the corrections. Root `AGENTS.md` wants it before completion is
  claimed; the manifest records it as NOT EXERCISED and defers it to the plan's final gate. Until then p02 is
  accepted in phase, not fully verified.
- *Unverified on one path.* The read of the setting is ordered by the company row on the person-started admission
  (proved by the two race tests). I did not confirm that a message-triggered admission and a conversation-started
  native call hold the company row before `capture_agent_on`; if one does not, the effect is only that a concurrent
  change may or may not apply to that run.
- *Handler-level UI test.* `memory_privacy_settings_form_…` calls the handler with a built form; the hidden
  `private` field's wire parsing rests on the capture form using the same pattern (`enabled`).
- **Resolution history (S1):** 2026-12-03 at `11A-P02-B1-R3`: the ordering question is answered in TASK and checked:
  `management::authorize_association_on` waits on the company row through `authorize_person_with_locks`
  (`workflow/management.rs:57-65`, `:123`) and runs outside the message-claim branch (`admission.rs:34-40`); native
  calls state the caller's company lock in their contract comment (`native_mcp/mod.rs:87-101`). The declared gaps and
  the full lib suite stay as recorded.

---

# Recheck `11A-P02-B1-R3` (correction of `11A-P02-B1-R2-F1`), 2026-12-03

Workflow implement-opus-reviewed-2_4; [TASK.md](TASK.md) "Correction for `11A-P02-B1-R2-F1`"; [REVIEW.md](REVIEW.md);
round note `11A-P02-B1-R3-N1`; reviewer Fable 5.2 (`claude-fable-5-2`), same agent; phase `11A-P02`; worktree
`/Users/mac02/orca/workspaces/openbot/plan08_ph1`; base and HEAD `a5c98fb3`; artifact
`ef7d0ba0f24f4cd74176cc701c2333fc4a825f37a48d52c50a472f777c78a7a8`. **No new finding.** No actionable finding of this
phase remains open.

