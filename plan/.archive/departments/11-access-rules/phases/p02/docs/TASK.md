# 11A-P02 — Agent home

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- **Phase.** p02 of plan 11 (`plan/11-access-rules/02-agent-home.md`), workflow implement-opus-reviewed-2_4, records
  `plan/11-access-rules/phases/p02/docs/`.
- **Roles.** Root = A: Opus 5.5 (`claude-opus-5-5`), effort xhigh as confirmed for this session. B = Fable 5.2 agent
  `a3953935b8f2e5cc0` (reports low effort; medium requested, not controllable), continued via SendMessage.
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, starting commit `a5c98fb3`.
  Preserved prior work: p01, accepted in phase at `0edf5d38930f37beac3fa0371a6a50b55ca1b8733db46f1899dd3a435e6bb31c`
  (uncommitted; p02 builds on it).
- **Prerequisites.** p01 accepted (above). Proposal 2 confirmed by the user 2026-12-02 (README rulings).
- **Coordination.** `plan/11-access-rules/COORDINATION.md` r2 (checked 2026-12-02): no notice targets p02
  (11A-C001 targets p03/p05).
- **Environment.** DATABASE_URL `openbot_p09p01_mac02`; tests on `TEST_DATABASE_URL` `openbot_p11p02_mac02_test` (fresh: the init migration changed in place);
  toolchain 1.95.0; target `scratchpad/target-b3`. Don't run `scripts/reset-db.sh`.

## Batches

One batch, 02A–02B, with one architecture gate (`11A-P02-D1`) before implementation: it adds a schema constraint,
changes who manages an agent and what it reaches, and changes plan 10's blueprint contract for agent membership.

## Trace (re-anchored at `0edf5d38…`)

- **Membership rows.** `department_members` (init schema ~15928), PK `(department_id, principal_id)`; the guard
  `guard_department_principal_kind` (~16453) derives `root_user_id` from the principal. Writers:
  `department_member_insert` (`department.rs:421`) via `write_placement_on` (`:458`; callers `add_department_member_on`
  → `add_member_on` (`:671`), `place_in_department_on` (`department/placement.rs:9`; agent creation, onboarding,
  the provisioning builder), `assign_department_role_on` (`department/roles.rs:7`; role only)) and
  `prepare_new_agent_placement_on` (`placement.rs:73`, creation before first publication). Removal:
  `remove_department_member_on` (`department.rs:513`; callers `remove_member_on`, root's agent removal
  `department/root.rs:107`). Unit deletion cascades member rows (`lifecycle.rs` `delete_department_on`).
- **Agent principal creation.** `create_agent_principal_on` (`participant.rs:476`), idempotent upsert; callers:
  company agent creation (`company_agent.rs:160`), the test-only `AgentPersistence::create`, `thread/message.rs`
  `resolve_author`. No membership is written today; an unplaced agent has none.
- **Management.** `agent_management_role` (init ~21349): any active member or role placement's manager, root managers
  when none is active. Consumers: `administration.rs:93` (`ManagementTarget::Agent`, behind `authorize_target_on`,
  used by publication `agent_publication/mod.rs:85`, drafts, skills, tool authoring), directory and lists
  (`agent_authoring/directory.rs`, `agent.rs:488`, `unit_resources.rs:193–219`, `provisioning_directory.rs:147`,
  `integration/binding.rs:319`), and `workflow_definition_management_role` (~21376) for agent-principal bindings.
  Every write path authorizes under the company row `FOR NO KEY UPDATE` (`authorize_person_with_locks`), the same
  lock placement writes hold.
- **Reach.** `agent_reaches` (~16093): every member and role placement and its ancestors, archived included; the
  root when none. Consumers: skills, connections, models, catalog (`skill.rs:331`, `company.rs:450`,
  `unit_resources.rs:331`, `agent_authoring/{choices,catalog}.rs`). Rust mirror: blueprint planner `reach`
  (`application/blueprint/plan/mod.rs:556`, `agents.rs` `agent_reach`).
- **Run without a desk.** `workflow_target_departments` (~17422): for an agent target, its active member and role
  placements, two rows meaning ambiguous. Consumers: run scopes `chain_on` (`run_scopes.rs:95`, ambiguous → no
  chain), goal inheritance (`workflow/goals.rs:76`), role context (`role_binding.rs:155`, ambiguous → refusal),
  `workflow_escalation_origin` and `guard_workflow_role_context` (SQL).
- **Picker.** `principal_choices` (`use_cases/department.rs:657`) → `principals(company, limit)` (persistence,
  `PRINCIPAL_CHOICE` `department.rs:102`): every person and agent.
- **Blueprint (plan 10).** Export writes an agent under the first unit it is a member of and names it in `members`
  elsewhere (`export.rs:5`). The planner's `members` (`plan/units.rs:370`) emits `AddMember`/`RemoveMember` per
  stated list; `written_agent` accepts an existing agent with any placement inside the target; `agent_reach` models
  placements as a set. Apply: `blueprint_apply/units.rs` `add_member`/`remove_member`/`assign_role` call the same
  persistence functions.

## Gate 11A-P02-D1 (revision 2)

r2 (2026-12-02) answers `11A-P02-D1-R1-F1`, `-F2` and takes `-S1`: D1.2, D1.3(a), D1.4 and D1.9 rewritten below;
the rest is unchanged from r1.

**D1.1 One home, in the database.** `department_members` gains `agent_id uuid`, derived by
`guard_department_principal_kind` as it derives `root_user_id` (the principal's `agent_id` for an agent, NULL for a
person; a mismatching explicit value is refused), and `CONSTRAINT department_members_agent_home UNIQUE (company_id,
agent_id)`. A second membership for one agent fails with that constraint. People keep any number of memberships.

**D1.2 The home is written by company-agent creation (r2, F2).** `insert_company_agent_identity_on`
(`company_agent.rs:136`), which holds the company write lock and has already authorized the placement target
(`placement_target`: the chosen unit, else the root), writes the home once: with a unit (`Complete`/`Deferred`)
`prepare_new_agent_placement_on` inserts it there as today; without one (`Unplaced`) it inserts the root membership
through the same insert and syncs the root's grants, so an unplaced agent gets a root member's desk grants (only a
root manager may create an unplaced agent, the same authority that may add an agent to the root today). History
records `MemberAdded` at the root as it does for a chosen unit. `create_agent_principal_on` stays a plain upsert
(the message path keeps its shared lock and writes no membership). Root membership for an agent carries access
level 0 (the existing insert's rule for non-owners). Principals inserted by raw SQL in test fixtures have no row:
SQL treats a missing home as "no unit" (D1.5, D1.6), with no fallback row written.

**D1.3 Placement writes move an agent.** `write_placement_on` takes the actor. For an agent principal:
- (a) **Authority, under the lock.** After locking the principals it checks `agent_management_role(actor, company,
  agent)` against the agent's current home; none → `NotFound("Principal not found in this company.")`, the same
  refusal a principal of another company gets. A creation passes it naturally: its home (chosen unit or root) is
  written by D1.2 before any later placement write, and the creator manages that unit; onboarding moves its
  root-homed agents as the owner. The callers' existing destination checks stay (`require_department_management_on` for members,
  `root_role_authority_on` for roles). This covers member adds, role grants, creation, onboarding and the
  provisioning builder, and blueprint apply, all of which call it under the company row lock.
- (b) **Membership = move.** Adding a membership deletes the agent's current one (another unit) and inserts the new
  one; grants are synced for both units; `Placed` reports `moved_from`; `add_member_on` and `place_in_department_on`
  record `MemberRemoved` in the old unit (acting role read for it under the lock) and `MemberAdded` in the new one,
  and the follow-reviewer refresh runs, as a removal's does.
- (c) Role writes never touch membership.

**D1.4 Removal and deletion keep exactly one (r2, F1).**
- Removing an agent's membership is refused everywhere, the root included (`BadRequest`: an agent always belongs to
  one unit; add it to another unit to move it, or delete the agent). Moving out is a move (D1.3), which needs the
  destination's manager, so no unit manager can hand an agent to the root's desks.
- Deleting a unit moves the agents homed there to its parent before the cascade, in the delete's transaction (the
  deleting actor manages the parent), and syncs the parent's grants (already synced there).
- Archiving keeps the row; an archived home behaves as D1.5/D1.6 say.

**D1.5 Management.** `agent_management_role` = `unit_management_role(user, company, h)` where `h` is the home when
it is active, else NULL (root management: owner, root admin, root head). Roles held elsewhere give no authority.
`workflow_definition_management_role` is unchanged: it already asks `agent_management_role` for agent-principal
bindings, so it follows (asserted by a test).

**D1.6 Reach.** `agent_reaches` = `unit_reaches` from the home (when active) and from each role unit (when active).
An archived home or role unit reaches nothing; no home reaches only through roles. The root fallback goes.

**D1.7 Run without a desk.** `workflow_target_departments(…, target)` returns the agent's home when active, one row
or none; role rows no longer count, so "ambiguous" can no longer arise for an agent (the function keeps its shape;
its callers' ambiguous arms remain for the desk/person cases they already cover).

**D1.8 Picker (02B).** `principals` takes the actor: people of the company as today, agents only where
`agent_management_role(actor, …)` is not NULL. The cut flag counts what the actor may pick.

**D1.9 Blueprints follow one home.**
- Export: an agent is written under its home; it no longer appears in another unit's `members` (comment and
  `docs/blueprints.md` updated).
- Plan: an existing agent written under a unit is inside the target only when its home is (`written_agent`; roles
  elsewhere no longer count), since its spec edits the agent. An agent named as a member (stated list or written
  under a unit) of two units in one document is refused (`Conflict`). An agent added to a unit other than its home
  is a move: the plan emits `AddMember` and no `RemoveMember` for the old home even when that unit's stated list
  omits it. An agent dropped from a stated list and placed nowhere else in the document is refused (`Conflict`, at
  that list: an agent always belongs to one unit), as D1.4 refuses the removal. `agent_reach` models the home as
  replaced by an added membership.
- Authority (r2, S1 taken): an `AddMember` or role step naming an existing agent carries
  `Authority::All([<the step's unit/role authority>, Authority::Agent(agent)])`, so the preview's `permitted` mark
  says whether the actor manages the agent (any home, inside the target or not) and apply's recheck (D1.3 a) is the
  backstop. A goal unit led by an agent homed in its office can be re-created by someone who manages that office.
- Docs (`docs/blueprints.md`, `docs/departments.md`): one home, moves, the refusals, and that an agent run without a
  desk works in its home, not in a unit it leads elsewhere (S1 second point).
- Apply needs no new code: `add_member_on` and the role writes carry D1.3.

**Invariants.** At most one membership per agent (DB). Every agent created through production paths has exactly one
(creation writes it, a move replaces it, removal is refused, unit deletion moves it to the parent). Every agent management and reach answer derives
from the home plus roles, written in one SQL function each.

**Failure modes.** Unauthorized move or role grant → `NotFound` from persistence (also for a caller that skipped the
use case). Concurrent moves serialize on the company row; the second sees the first's home and is checked against
it. A publish racing a move serializes on the company row and authorizes against the home it reads.

**Affected contracts.** `DepartmentPersistence::principals` signature (actor); `write_placement_on` signature;
blueprint planner behaviour for agent membership (plan 10 contract: docs and tests updated). No HTTP shape changes.

**Verification plan.** `agent_home_` (constraint refusal; creation lands on root; a unit lead creates an agent in
their unit directly and through the provisioning builder; move needs both; removal refused below and at the root;
unit deletion moves to parent; reach/management from home and
roles, archived home); `agent_home_takeover_` (B's manager adding A's agent as member or role holder → `NotFound`
via use case and via persistence directly; after A's manager makes the agent lead of a unit under B, B's manager
still cannot edit or publish it, and `workflow_definition_management_role` follows); `agent_home_competing_` (two
moves of one agent → one home; move racing publish in both queue orders → publish refused or applied under the old
home's manager); `agent_home_picker_` (02B); `agent_home_blueprint_` (move, double home refused, dropped agent
refused, an outside agent's step authority, roundtrip). Existing `delegated_agent_management_`, `run_scope_`, `manages_unit_`, `blueprint_`,
`department_` families pass with fixtures updated to one home.

## Gate 11A-P02-D2 (revision 3): private memory per agent (answers `11A-P02-B1-R1-F2`)

r3 (2026-12-03) corrects the D2.2 lock order (`11A-P02-D2-R2-F1`) and takes `-R2-S1`'s clarifications in D2.3 and D2.5.
B accepted r2 except for that line and will confirm r3 at the `11A-P02-B1-R2` recheck. r2 (2026-12-03) answered
`11A-P02-D2-R1-F1` to `-F3` and took the useful parts of `-S1`. The rewritten parts are
D2.3 (scope), D2.3a (base rows), D2.4 (wording), D2.5 (inheritance, concurrency, existing content), D2.6 and D2.7.

**User decisions (2026-12-02), on F2's two consequences.**
- *Memory.* An agent homed at the root is like any other home: its default write and thread capture go to the root's
  memory. The user chose this option plus a per-agent setting that keeps an agent's memory private. The question and
  answer concerned runs outside a desk (the home case).
- *Builder.* The user named no option for the Builder. The recommended option stands, and the user may still
  overturn it: a Builder homed at the root works where its person manages, like a Builder in any unit. The docs
  change (F3).

**D2.1 Storage.** A new table, beside the capture policy and shaped like it:

```sql
memory_agent_privacy (company_id, agent_id, private boolean NOT NULL, revision bigint NOT NULL CHECK (revision > 0),
  changed_by uuid NOT NULL, reason text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500), changed_at timestamptz NOT NULL,
  PRIMARY KEY (company_id, agent_id),
  FOREIGN KEY (company_id) REFERENCES memory_tenants(company_id) ON DELETE CASCADE,
  FOREIGN KEY (company_id, agent_id) REFERENCES agents(company_id, id) ON DELETE CASCADE)
```

- A missing row means "shared", the D1 behaviour.
- It is company memory policy, not agent configuration. It is not in agent revisions, the agent API or blueprints.
- It goes with the agent and with the tenant. No production code deletes a tenant row, so the tenant cascade means
  the company is gone.

**D2.2 Who sets it.**
- The setter is `set_privacy_on`, shaped like `set_capture_on`. Only an owner or admin may use it
  (`tenants::lock_authority`, which takes the company row `FOR NO KEY UPDATE`; concealed `NotFound` otherwise).
- Lock order (r3): users → company (`FOR NO KEY UPDATE`) → agent (`FOR SHARE`) → tenant (`FOR SHARE`) → privacy
  row (`FOR UPDATE`). This is the `memory/tenants.rs` order that `set_capture_on` follows, with this table placed
  beside `memory_agent_capture`.
- It needs a reason (1–500 characters) and an expected revision (a stale one is a `Conflict`), and needs the tenant
  row in any state. The setting writes nothing itself, so it is allowed while memory is disabled.
- It logs ids and the new value, never the reason.
- Owners and admins set it, while the home's manager manages the agent's configuration. Memory policy (capture,
  privacy) is company settings; the docs say so in one sentence.

**D2.3 Effect: runs outside a desk or room only, frozen at admission (r2, F1).**
- `capture_agent_on` (`workflow/run_scopes.rs`) builds each acting agent's run scopes. It reads the agent's row only
  when the run has no desk (`desk.is_none()`), which is exactly when the chain comes from the agent's home. A room
  turn passes the room as its desk, so rooms are excluded too.
- When the row says private, `capture_agent_on` clears `write_unit` before `insert_units_on`, so that acting agent
  gets no unit `write` row. A desk or room run of a private agent is unchanged: it writes to the desk's or room's
  unit as under D1.
- Everything below follows from the agent's frozen rows, with no other code path changed:
  - the preamble says `Memory write scope: personal`;
  - `MemorySaveTarget::Default` resolves to personal for the memory tool;
  - thread capture targets personal (`agent_history/capture.rs`), and so does its readiness check (`recall.rs`);
  - an explicit `scope: "unit"` save by the tool is refused with `memory.scope_unavailable`;
  - reads (own unit, ancestors, a lead's direct children) are unchanged;
  - private-session capture goes, as before, to the person's private memory. In a person's private session the tool's
    default save also goes to that person's private memory, because the agent's own personal scope is not writable
    there (r3).
- "The agent's own memory" is its personal namespace, which is in every run of the agent, desks and rooms in other
  units included. Personal memory already worked this way; the docs say so (r3).

**D2.3a Base rows are never changed (r2, F2).** The run's base rows (`acting_principal_id IS NULL`) keep their write
row. Their readers keep their behaviour:
- budgets, usage attribution and the goal roll-up;
- resource reach;
- the Builder's run unit;
- the workflow `memory.save` step, which resolves `scope: {unit: own}` from the base rows.

A workflow step is the procedure's write, with the scope its author stated, not the agent's own memory. The setting
governs only the agent's own writes: its memory tool and its thread capture.

**D2.4 UI.** The company memory page lists each agent with a form beside capture, labelled "Memory outside a desk:
shared with its home department / kept in the agent's own memory". The form shows the current state, revision and last
change with its reason, and takes a reason. The view type gains `MemoryAgentPrivacy { private, revision, changed }` on
`MemoryAgentCapture`, read by the same bounded agent list (100 agents; the page already says when more are not
listed).

**D2.5 Failure modes, inheritance and existing content.**
- No tenant: the setter refuses with `BadRequest("Memory is not enabled")`, and admission sees no row (shared).
- Agent deleted: the row cascades.
- Inheritance: child runs and native continuations copy sealed scopes, so they keep the value their root run was
  admitted with.
- Concurrency: the setter holds the company row `FOR NO KEY UPDATE`; admission holds the company row before it
  reads the setting (r3 wording). So each admission sees the value from before or after a change, never a mixture. The competing test
  (D2.6) proves both orders.
- Existing content: facts and captures already written stay where they are when the setting changes, in either
  direction. The page and `docs/workflow-operations.md` say so.

**D2.6 Verification plan.**
- The setter:
  - an admin sets and clears it;
  - a member gets `NotFound`;
  - a stale revision is a `Conflict`;
  - with no tenant it is refused.
- A desk-less run of a private agent homed at the root:
  - its rows have no unit write, and the scope context has `write_unit: null`;
  - the preamble says personal;
  - a default tool save is delivered to the agent's personal namespace;
  - thread capture targets the agent's personal namespace;
  - an explicit unit save is refused with `memory.scope_unavailable` and creates no intent (this restores the
    refusal test p02 retargeted);
  - the base rows keep their write row.
- A desk run of the same private agent: its unit write row is present.
- A desk-less run with two acting agents, one private: only that agent loses its unit write.
- Inheritance: a child run's copied scopes keep the root run's value.
- Cleared again: the next desk-less run writes to the root.
- A competing setter and admission, in both orders behind a held company lock: the admitted run's rows match the
  value that committed first.
- The UI form renders and posts.
- Run the memory, run-scope and capture families.

**D2.7 Docs and records.**
- `docs/agent-authoring.md` (desk-less run: home; the private setting).
- `docs/workflow-operations.md` (the memory settings page: the new form, who sets it, what it affects).
- `plan/11-access-rules/README.md` (record the user's decision with the p02 rulings).

## Implementation (02A–02B, per gate r2)

- **Schema** (init migration). `department_members.agent_id` derived by `guard_department_principal_kind` (mismatch →
  `department_members_agent`), `UNIQUE (company_id, agent_id)` `department_members_agent_home`. `agent_reaches`:
  home and role units, active only. `agent_management_role`: `unit_management_role` of the active home, NULL (root)
  otherwise. `workflow_target_departments`: an agent target's active home only. `workflow_definition_management_role`
  unchanged (follows through `agent_management_role`).
- **Placement writes** (`department.rs`). `agent_home_on`, `require_agent_manager_on` (NotFound) in
  `write_placement_on`, which now takes the actor; a membership for an agent homed elsewhere deletes the old row
  (`Placed.moved_from`) and syncs both units; `record_member_added_on` writes `MemberRemoved` (old) and `MemberAdded`
  (new) and refreshes follow reviewers after a move (`add_member_on`, `place_in_department_on`).
  `remove_department_member_on` refuses any agent (`AGENT_HAS_A_HOME`, BadRequest), which also covers the root path.
- **Creation** (`placement.rs`, `company_agent.rs`). `prepare_new_agent_placement_on(…, Option<AgentPlacement>)`:
  without a unit, `home_new_agent_on` inserts the root membership (root management required); the grant sync runs
  last through `place_in_department_on(root)` for `Unplaced`, as for `Complete`. Test-only `AgentPersistence::create`
  writes the root home too (fixture parity).
- **Unit deletion** (`lifecycle.rs` `rehome_agents_on`): agents homed in the unit move to the parent before the
  cascade; an archived parent refuses (`Conflict`). No history entry for the re-home (the deletion is recorded).
- **Picker (02B).** `DepartmentPersistence::principals(scope, limit)`: persons, and agents with
  `agent_management_role(actor)`.
- **UI.** Members card offers no Remove on agent rows (`removable_member`), taking B's `11A-P02-D1-R2-S1`.
- **Blueprints.** `PrincipalRecord.agent` (read with the address); `PlanAgent::home()`; planner `homes`/`left_homes`
  with `check_homes` (two homes → Conflict at the second list; dropped and not re-homed → Conflict); `placing` wraps
  AddMember/AssignRole of an existing agent in `Authority::All([…, Agent])`; `permitted`/preview use the home;
  `written_agent` requires the home inside the target; `agent_reach` treats an added membership as replacing the
  home and a move as narrowing. Export doc comment: written under its home.
- **Docs.** `docs/departments.md` (members, administration table), `docs/blueprints.md` (agents field, "Agents have
  one home").

## Corrections for `11A-P02-B1-R1` and the D2 implementation (gate D2 r3), 2026-12-03

- **F1 (room rosters).** `DepartmentPersistence::principals(scope, agents: ChoiceAgents, limit)` with
  `ChoiceAgents { Managed, All }` (`application/ports/department.rs`); the SQL keeps every agent for `All`. Department
  placement passes `Managed` (`ui_departments.rs`), the two room roster pickers pass `All` (`ui_rooms.rs`), so a room
  can name any agent of the company again, as before this phase.
- **F2 (root memory, the Builder).** User decision (README "Rulings on the agent home's consequences"): memory follows
  the home, root included, plus the per-agent private setting of gate D2. The Builder keeps the root as its working
  unit (recommended option; the user's answer is open).
- **F3 (docs).** `docs/departments.md` (agent reach, archived home, archive refusal), `docs/blueprints.md` and
  `docs/agent-builder-context.md` (the Builder's reach), the `role_binding::context_on` comment;
  `docs/agent-authoring.md` (desk-less run = home, the private setting, personal reach, private-session saves) and
  `docs/workflow-operations.md` (the privacy form, owner/admin only, frozen at admission, moves nothing; the
  thread-capture target corrected to the desk's department, which it has been since Plan08).
- **F4 (blueprint leads).** `CreateUnit` with an existing agent as lead carries `placing(lead, Unit(parent))`, i.e.
  `All([Unit(parent), Agent(lead)])` (`application/blueprint/plan/units.rs`).
- **F5 (grant sync on moves).** `department_agent_home_tests.rs`: an agent moved root → a → gamma holds the grant of
  its current home only; deleting `below` re-grants `a`.
- **S1.** Stray and outside refusals asserted as `AppError::NotFound`; deleting a unit under an archived parent is
  a `Conflict` and moves nothing.
- **D2 storage and setter.** Init migration: `memory_agent_privacy` (after `memory_agent_capture`).
  `application/memory/settings.rs`: `MemoryAgentPrivacy` on the capture view, `MemoryPrivacyChange`,
  `MemorySettingsStore::set_memory_privacy`, use case `set_privacy`. `adapters/persistence/memory/privacy.rs`:
  `privacy_view_on`; `set_privacy_on` (lock order users → company `FOR NO KEY UPDATE` → agent `FOR SHARE` (NotFound)
  → tenant `FOR SHARE` (BadRequest "Memory is not enabled") → privacy row `FOR UPDATE`; revision check → Conflict;
  log without the reason); `agent_memory_private_on`.
- **D2 admission.** `run_scopes::capture_agent_on` takes `ActingAgent { agent, principal }` and, when `desk` is
  `None` and the agent is private, clears `write_unit` before inserting its rows. Both callers (`capture_on`,
  `native_on`) pass the acting agent; the admission path holds the company row from
  `authorize_person_with_locks` before capture. Base rows are untouched.
- **D2 UI.** `company_memory.rs`: `PRIVACY_TEXT` and `privacy_form` beside capture; route
  `POST /ui/companies/{company}/memory/privacy` (`workflows/ui/memory.rs`, in `WRITE_ROUTES`).

## Verification mapping (gate r2 → tests)

| Gate item | Test (decisive assertion) |
| --- | --- |
| D1.1 one membership in the database | `department_schema_refuses_external_and_system_principals` (second raw membership refused by `department_members_agent_home`); `agent_home_one_membership_from_creation_and_moves` (raw second insert hits the same constraint) |
| D1.2 home written by creation | `agent_home_one_membership_from_creation_and_moves` (no unit → `[root]`, with a unit → `[unit]`; a unit lead cannot create an unplaced agent); `onboarding` and `provisioning_builder` tests (unplaced and implicit → root) |
| D1.3(a) actor must manage the agent, NotFound | `agent_home_takeover_is_refused_as_not_found` (member, role holder, the persistence port directly; Beta's manager still cannot publish after the owner makes the agent lead under Beta) |
| D1.3(b) membership is a move with history | `agent_home_one_membership_from_creation_and_moves` (one home after the move; `MemberRemoved` at the old unit); `agent_home_competing_moves_and_publish_agree` |
| D1.3(c) roles leave membership | `agent_home_management_reach_and_run_unit_follow_the_home` (lead of `goal`, home stays `a`) |
| D1.4 no removal; deletion moves to the parent | `agent_home_one_membership_from_creation_and_moves` (BadRequest at a unit and at the root; deleting `below` homes the agent in `a`); `agent_home_management_reach_and_run_unit_follow_the_home` (archived parent → Conflict, nothing moved) |
| D1.5 management by the active home | `agent_home_management_reach_and_run_unit_follow_the_home` (home lead manages, role unit's lead does not; archived home → root's); `manages_unit_agent_home_decides_and_the_root_home_is_the_roots`; `delegated_admin_agent_managed_lists_and_the_home_share_the_same_predicate` |
| D1.6 reach = active home + active role units | `agent_home_management_reach_and_run_unit_follow_the_home` (home, led unit and its ancestor reach; elsewhere not; archived home not) |
| D1.7 desk-less run unit = active home | same test (`run_units` = `[a]`, empty once archived); `memory_scope_admission_active_own_binding_follows_the_agent_home` |
| D1.8 picker | `agent_home_picker_offers_managed_agents_only` |
| D1.9 blueprints | `agent_home_blueprint_one_home_moves_and_refusals` (two homes Conflict; dropped-not-rehomed Conflict; move = `AddMember` under `All([unit, Agent])`, no `RemoveMember`); updated `plan_tests`, `plan_agent_rules_tests`, `export_tests` |
| Concurrency (competing claimants) | `agent_home_competing_moves_and_publish_agree` (two moves leave one home; move vs publish by the old home's manager in both orders) |

**Gate D2 r3 → tests.**

| Gate item | Test (decisive assertion) |
| --- | --- |
| D2.2 setter: admin sets and clears, member/stranger/other company refused, stale revision, blank reason, no tenant | `memory_privacy_settings_form_is_owner_admin_only_revision_checked_and_states_its_reach` (production route; "Memory is not enabled" before enable; denial without a form; "reload and retry"; "Give a reason"; stored row revision 2 by the owner) |
| D2.3 desk-less private run: no unit write, `write_unit: null`, preamble personal | `memory_privacy_private_agent_freezes_no_write_unit_outside_a_desk` (real preparation; `scope_context` `{"write_unit":null,…}`); `memory_privacy_admission_clears_only_a_private_agents_deskless_unit_write` (actor rows: no unit write, home readable, personal row) |
| D2.3 default save / capture target personal | private session: `memory_privacy_private_agent_saves_personally_and_refuses_a_unit_save` (delivery `scope: principal`, the person's principal) and the capture-rule assertion in `…freezes_no_write_unit_outside_a_desk`; no private session: `memory_privacy_admission_two_acting_agents_only_the_private_one_loses_its_unit_write` (`memory_write_scope(eligible_on(…), Default)` = the agent's own principal) |
| D2.3 explicit unit save refused, no intent | `memory_privacy_private_agent_saves_personally_and_refuses_a_unit_save` (`memory.scope_unavailable`, no deliveries) |
| D2.3a base rows keep their write | `memory_privacy_admission_clears_only_a_private_agents_deskless_unit_write` (base `unit_write` = home) |
| Desk run unchanged | same test (desk run of the private agent writes to the desk's unit) |
| Two acting agents, one private | `memory_privacy_admission_two_acting_agents_only_the_private_one_loses_its_unit_write` (production `capture_on` with a two-agent manifest on an unsealed run under the company row) |
| Cleared again | `memory_privacy_admission_clears_only_a_private_agents_deskless_unit_write` (next run writes to the home; the earlier run keeps its frozen value) |
| Inheritance | cited: `memory_scope_admission_real_child_keeps_historical_report_ids_and_labels_after_rename_or_delete` (a real child's tuples equal the parent's frozen tuples after live changes); privacy lives only in those tuples |
| Concurrency, both orders | `memory_privacy_admission_competing_setter_first_freezes_the_private_value`, `…_admission_first_freezes_the_shared_value` (setter and admission queue in a fixed order behind a held company row; the run freezes the value that committed first) |
| Detection | M4: removing the clear fails 5 of these tests |

**Not proved by these tests.** A child-copy test with a private root on a real child (the native-run helper that
makes real children is private to another fixture; the inheritance row cites the generic copy test). Thread capture
end-to-end for a private agent: the capture target is asserted through the shared rule (`memory_write_scope` over
`eligible_on`) that `agent_history/capture.rs` and `recall.rs` call, not by running a captured exchange. The "no local
unit" refusal for an agent with no home stays unreachable; the explicit unit save refusal is reachable again through
the private setting and is tested above.

**Renamed or replaced tests.**
- `manages_unit_agent_placements_use_any_managed_unit_and_no_unit_uses_root` → `manages_unit_agent_home_decides_and_the_root_home_is_the_roots`.
- `delegated_admin_agent_managed_lists_and_any_placement_share_the_same_predicate` → `delegated_admin_agent_managed_lists_and_the_home_share_the_same_predicate`.
- `memory_scope_admission_active_own_binding_refuses_zero_or_ambiguous_placement` → `memory_scope_admission_active_own_binding_follows_the_agent_home` (an agent's run unit can no longer be zero or ambiguous).
- `memory_scope_tools_explicit_unit_save_without_a_local_unit_creates_no_intent` → `memory_scope_tools_explicit_unit_save_on_an_unready_home_creates_no_intent` (see "Not proved").
- `direct_binding_role_activation_and_roster_mutations_require_exactly_one_department` → `direct_binding_role_activation_follows_the_agent_home` (activation in the root home, follows each move, removal refused).
- `direct_binding_competing_activation_and_roster_write_preserve_unambiguous_context` → `direct_binding_competing_activation_and_move_keep_one_context` (both commit; one context, the new home).
- Rewritten in place: `direct_binding_role_admission_and_competing_roster_write_capture_one_current_department` (the move always commits; the admission either captured the old home's lead or is refused `NoHolder` in the new home), `unit_archive_rechecks_direct_role_bindings_on_archive_and_restore` (the archive refusal stays; the restore is no longer ambiguous because the move left the archived unit).

**Added for the corrections and D2.** `agent_home_blueprint_role_and_created_lead_carry_the_agents_authority`
(F4); the F5 assertions in `department_agent_home_tests.rs`; the seven `memory_privacy_` tests above (new file
`memory_privacy_admission_tests.rs`, mounted in `role_snapshot_tests.rs`). `direct_binding` in
`direct_role_admission_tests.rs` is now `pub(super)` for reuse. Fixture: `SearchFixture::with_private_tools` and
`Tools::private` set the agent private before admission.

**Fixture changes (production parity).**
- Test-only `AgentPersistence::create` writes the root home, as company-agent creation does.
- Persistence in workflow fixtures, the history thread fixture, the crash child and the reconstructed crash-test
  persistence set the app domain `agents.test`: a root desk's roster now names root-homed agents by address.
- Raw membership inserts for an agent delete its home first (a move); blueprint documents place each agent once.
- Memory tool tests: the fixture's agent now lives at the root, so the root namespace is its own `unit` (not
  `ancestors`) and its default write scope is the root; saves that test personal memory say `"scope":"personal"`.
- `scope_owner_tests` moves the agent on instead of removing it.
- `RoleFixture` homes its agent in the unit it leads (before: it led `team` from no unit).
- Channel-call fixtures create a desk at the root and move it by SQL; they now re-derive its grants
  (`rederive_desk`), so root members keep no stale root-desk grant. The G7 members-only desk sits in its own unit.
- `provisioning_losing_an_address_race_is_a_conflict_refusal`: the rival desk sits in its own unit. Homing an
  unplaced agent locks the root row, which waits behind the rival's uncommitted reference to it before the
  address pre-check. A chosen unit was already locked the same way; recorded as expected behaviour.
- `unit_archive_listing_leaves_archived_units_out_unless_asked`: the agent lives in `active` and leads `dormant`.
- Expectations: `api_agents_carry_no_retired_runtime_fields` and `provisioning_lists_agents_and_models` list the
  root for an unplaced agent.

## Checks (B1, 2026-12-02)

Environment: toolchain 1.95.0, `CARGO_TARGET_DIR=scratchpad/target-b3`, `TEST_DATABASE_URL` `openbot_p11p02_mac02_test`,
`DATABASE_URL` `openbot_p09p01_mac02`, `--locked --offline`.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| New tests | `cargo +1.95.0 test --lib -- agent_home_` | 7 passed | `logs/11A-P02-focused.txt` |
| Mutations | M1 manager check removed → `agent_home_takeover_is_refused_as_not_found` fails; M2 removal refusal removed → `agent_home_one_membership_from_creation_and_moves` fails; source restored (no `MUTATION` left) | both detected | `logs/11A-P02-B1-R1-mutation.txt` |
| Full lib, run 1 | `cargo +1.95.0 test --lib` | 5558 passed, 16 failed; 13 deterministic fallout fixed (see fixture changes), 2 load timeouts, 1 pre-existing | `logs/11A-P02-lib-full.txt`, `logs/11A-P02-lib-failures-rerun.txt` |
| Full lib, run 2 (after fixes) | `cargo +1.95.0 test --lib` | 5570 passed, 4 failed, 37 ignored | `logs/11A-P02-lib-full-2.txt` |
| Run-2 failures in isolation | `-- cloudroom_e2e_cut_points doop_agent_observe_policy_keeps_error agent_history_e2e_process_crash_before_successor_wakeup`, twice | 3 passed both times | `logs/11A-P02-lib-full-2-rerun.txt` |
| Formatting | `cargo +1.95.0 fmt --all -- --check` | clean | `logs/11A-P02-fmt.txt` |
| Whitespace | `git diff --check` | clean | `logs/11A-P02-diff-check.txt` |
| Clippy | `cargo +1.95.0 clippy --locked --offline --all-targets` | exit 0; 10 warnings, all on lines this phase did not write (9 `redundant_field_names` from `73afd5a76` and earlier; 1 in `attribution/mod.rs`, unchanged) | `logs/11A-P02-clippy.txt` |

**Run-2 failures.** `doop_agent_current_preparation_reaches_ready_before_model_io` (9 vs 7) fails before this phase
too (p01 and plan 10 records). The other three pass in isolation, twice. They time out or lose their child process
only under the 70-minute full run: `cloudroom_e2e_cut_points_…`, `doop_agent_observe_policy_…` (also timed out in
run 1) and `agent_history_e2e_process_crash_before_successor_…` (failed the same way in plan 10 p05,
`10B-P05-B2-focused.txt`). Recorded as load-sensitive, not regressions; not proved unrelated beyond that.

**Not run.** Migrations on a fresh database other than the test database (the test database was created fresh
for this phase, which applies the init migration). The sqlx offline cache is unchanged: this phase adds no
compile-time macro queries.

**Test-name accounting.** Diff against `a5c98fb3`: 6 test names removed, each renamed above. Added: the renames;
`agent_home_blueprint_one_home_moves_and_refusals`; p01's `knowledge_scope_a_lead_who_also_decides_counts_each_child_once`;
and the new file `department_agent_home_tests.rs` (5 tests).

## Checks (B1-R2, 2026-12-03)

Environment as for B1, except `TEST_DATABASE_URL` `openbot_p11p02b_mac02_test` (created fresh: the
`memory_agent_privacy` edit to the init migration makes the older test database a `VersionMismatch`).

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Affected families, stale DB | `cargo +1.95.0 test --lib -- agent_home memory_ run_scope direct_binding channel_call department delegated provisioning blueprint room unit_archive role_snapshot agent_api memory` on `openbot_p11p02_mac02_test` | 242 failed, all `VersionMismatch(20260817000000)`; superseded | `logs/11A-P02-focused-2-stale-db.txt` |
| Affected families | same filters on `openbot_p11p02b_mac02_test` | 1423 passed, 1 failed (`the_memory_provider_schema_is_gone`: the exact memory table/column allowlist lacked `memory_agent_privacy`; fixed) | `logs/11A-P02-focused-2.txt` |
| Schema allowlist after the fix | `-- the_memory_provider_schema_is_gone schema` | 146 passed | `logs/11A-P02-schema-allowlist.txt` |
| Mutations | M3 F4 authority reverted → `agent_home_blueprint_role_and_created_lead_carry_the_agents_authority` fails; M4 private clear removed → 5 `memory_privacy_` tests fail; sources restored (`cmp`) | both detected | `logs/11A-P02-mutation.txt` |
| Formatting | `cargo +1.95.0 fmt --all -- --check` | clean | `logs/11A-P02-fmt.txt` |
| Whitespace | `git diff --check` | clean | `logs/11A-P02-diff-check.txt` |
| Clippy | `cargo +1.95.0 clippy --locked --offline --all-targets` | exit 0; the same 10 warnings on lines this phase did not write | `logs/11A-P02-clippy.txt` |

**Not run.** The full lib suite after the corrections (run 2 above predates them; the families cover the changed
behaviour and the schema; the plan's final gate runs the full suite). Migrations on a database other than the fresh
test database.

## Correction for `11A-P02-B1-R2-F1` (2026-12-03)

`THREAD_CAPTURE_TEXT` (`company_memory.rs`, shown on the page and as the capture confirmation) now states the rule the
code follows: a thread capture lands where the agent's default save would — the channel's or room's department, the
home outside them, or the agent's personal memory when kept private; readers of that memory cleared to the label can
recall it. The pinned assertion in `memory_capture_settings_form_…` follows (matching a fragment without an
apostrophe, which the page escapes). `docs/workflow-operations.md` names desk, room and direct threads and all three
targets; the comments in `application/memory/settings.rs` (`MemoryCaptureKind`) and `agent_history/capture.rs` say the
same. On `-R2-S1`'s ordering question: message-triggered admissions call `management::authorize_association_on`
outside the message-claim branch (`admission.rs`), which takes the company row through
`authorize_person_with_locks`; native calls are admitted under the caller's company lock (`native_mcp::admit_on`
contract comment).

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Affected tests | `-- memory_tests memory_capture memory_privacy THREAD_CAPTURE company_memory cross_origin` | 29 passed (first attempt failed on the escaped apostrophe in the new assertion; fixed) | `logs/11A-P02-B1-R2-F1-focused.txt` |
| fmt, diff-check, clippy | as before | clean; the same pre-existing warnings | `logs/11A-P02-fmt.txt`, `logs/11A-P02-diff-check.txt`, `logs/11A-P02-clippy.txt` |

## Status

- 2026-12-02: p02 started; records created; gate `11A-P02-D1` r1 written for B.
- 2026-12-02: B `11A-P02-D1-R1`: F1, F2 (medium), S1; gate revised to r2 (D1.2, D1.3 a, D1.4, D1.9).
- 2026-12-02: B `11A-P02-D1-R2` PASS on gate r2 (note R2-N1; optional R2-S1: hide removal control for agent rows). Implementation started.
- 2026-12-02: 02A–02B implemented and checked (Checks above). Snapshot and B batch review `11A-P02-B1-R1` next.
- 2026-12-02: B `a3953935b8f2e5cc0` (Fable, medium requested) stopped on a usage limit before writing any record and was stopped. On the user's instruction ("use fable5.2/high as reviewer") a fresh B runs as Fable 5.2 at high effort for `11A-P02-B1-R1` and later rounds.
- 2026-12-02: B (Fable 5.2, high) `11A-P02-B1-R1`: F1, F2 (medium), F3, F4, F5 (low), S1. F2 went to the user, who chose to keep root memory as the home's plus a per-agent private-memory setting; gate `11A-P02-D2` r1 written. The Builder keeps its reach from the root (the recommended option, recorded while the user's answer is open). F1 and F3–F5 are being fixed.
- 2026-12-03: B `11A-P02-D2-R1` (gate D2 r1): F1 (medium), F2, F3 (low), S1. Gate revised to r2: desk-less runs only; base rows and the workflow step unchanged; inheritance, concurrency and existing content stated; plan and docs extended. F1, F3, F4 and F5 of `11A-P02-B1-R1` are fixed in the working tree.
- 2026-12-03: B `11A-P02-D2-R2`: R1 findings resolved; one low finding (the D2.2 lock order) and S1. Gate r3 fixes the line and takes the clarifications; B will confirm r3 at `11A-P02-B1-R2`. D2 implementation started.
- 2026-12-03: F1–F5, S1 fixed; gate D2 r3 implemented with tests and docs; checks B1-R2 above. Snapshot and B recheck `11A-P02-B1-R2` next.
- 2026-12-03: B `11A-P02-B1-R2`: all R1 findings resolved, gate D2 r3 confirmed; one low finding F1 (stale page text) and S1. F1 fixed; recheck `11A-P02-B1-R3` next.
- 2026-12-03: B `11A-P02-B1-R3` PASS on `ef7d0ba0…` and gate D2 r3. Root recomputed the digest (unchanged): p02 **accepted in phase** at `ef7d0ba0f24f4cd74176cc701c2333fc4a825f37a48d52c50a472f777c78a7a8`. Not fully verified until the plan's final full-suite gate; declared gaps in "Not proved". COORDINATION r3.
