# 10B-P03 — Apply

## Identity

- Plan `plan/10-blueprints/`, phase p03 (`03-apply.md`), workflow implement-opus-reviewed-2_4, record root
  `plan/10-blueprints/phases/p03/docs/`.
- Root = author A: Opus 5.5 (`claude-opus-5-5`). Reviewer B: Fable 5.2 (reports effort low; medium unavailable,
  disclosed), agent `a3953935b8f2e5cc0` (same reviewer as p01 and p02).
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `964626c3`. Starts from the
  accepted p02 artifact `dcbd7a1db891eac4dc4897d05bf0e3c2b96660145d0c4df6e9dd7cf5702192cc` (uncommitted working
  tree; p01 and p02 files are prerequisites — the p03 batch diff is against that artifact).
- Authorizations: user "when this plan is complete, commit and start with next plan"; plan 10 decisions of 2026-11-28
  (README). No commit of plan 10 without the user's word.
- IDs `10B-P03-…`.

## Coordination

- `plan/10-blueprints/COORDINATION.md` r5. Notices targeting p03: `10B-C001` r2 (format contract) and `10B-C002` r1
  (plan contract for apply). Both acknowledged here; dispositions are in the gate below.

## Requirements

`plan/10-blueprints/README.md`, `03-apply.md` batches 03A–03E and focused checks; AGENTS.md at root, `src/`,
`src/application/`, `src/adapters/`, `src/adapters/persistence/`.

## Status

- Gate `10B-P03-D1` r2 PASS (`10B-P03-D1-R2`). B1 implemented; batch review `10B-P03-B1-R1` asked for changes (F1–F4, S1, S2).
  All six are corrected ("B1-R1 corrections"). Recheck `10B-P03-B1-R2` PASS at
  `c8d3fadf1952bb1266f7807551640db20bda3e57fbe1721f88bca4406c267ca5`, recomputed by root.
- **Accepted in phase 2026-11-29 at `c8d3fadf…`.** Not integrated or committed: that waits for the user's word.

## Batches

- **B1 — 03A–03E as one batch**: record, apply operation, owners (with the extractions D1.4 names), route, competing
  writers, and the focused checks. One batch: the record, the protocol and the owners are reviewed together, and
  splitting would review the protocol with no owners.

## Owner trace (03C, 2026-11-29)

Traced by a read-only search agent and spot-checked by A (`roles.rs`, `department.rs:495–525`, `lifecycle.rs:25–60,
160–180`, `audit.rs:90–160`, `use_cases/skill.rs`, `use_cases/agent.rs:340–353, 634–675`, `provisioning.rs:188`).
Paths are under `src/adapters/persistence/` unless written in full.

| Operation | Owner today | Authority check | `_on` today |
| --- | --- | --- | --- |
| CreateUnit | `create_department_with_id_on` (`department/lifecycle.rs:31`) | caller `PostgresDepartments::create` (`department.rs:603`): `require_department_management_on(parent)` | yes; the check is in the caller |
| UpdateUnit | `update_department_on` (`lifecycle.rs:163`) | caller `update` (`department.rs:625`): `require_parent_management_on`; the caller writes the audit | yes; check and audit are in the caller |
| Archive / Restore | `archive_department_on` / `restore_department_on` (`department/archive.rs:261`, `:363`) | caller (`department.rs:660`, `:674`) passes `acting` from `require_parent_management_on` | yes; the check is in the caller |
| Add / RemoveMember | `add_department_member_on` / `remove_department_member_on` (`department.rs:503`, `:513`) | caller `add_member` / `remove_member` (`:744`, `:769`): `require_department_management_on(unit)`; the caller writes the audit | yes; check and audit are in the caller |
| Assign / ClearRole | `assign_department_role_on`, `clear_department_role_on` (`department/roles.rs:7`, `:42`) | inside: `root_role_authority_on` | yes |
| SetBudget | `unit_budgets::set_on` / `clear_on` (`unit_budgets.rs:69`, `:109`) | inside: `authorize_on` | yes |
| Create / UpdateSkill | private `insert_skill` / `update_skill` (`skill.rs:150`, `:489`), generic over `Executor` | use case only (`use_cases/skill.rs:335`, `:398`); no lock, no transaction | no |
| CreateAgent | `create_agent_on` (`workflow/provisioning_builder.rs:17`) | inside: `authorize_target_on` | yes; takes the builder's `CreateAgent` (name, slug, description, prompt, provider, model, unit, built-in tool names, skill slugs) |
| UpdateAgent | `save_company_agent` (`agent_authoring/mod.rs:40`) using `update_agent_on` (`agent.rs:325`); publish is separate (`publish_agent`, `agent_publication/commands.rs:33`) | use case `verify_manager` plus `LockedAgentPublication::lock` (`authorize_target_on`) | save opens its own transaction; no save-and-publish in one transaction |
| CreateDesk | `ChannelPersistence::create` (`channel.rs:340`) using `insert_channel_row_on` | caller: `authorize_target_on` | no; the check is in the caller |
| UpdateDesk / UpdateRoom settings, SetUpOwnDesk | `update_channel_on` (`channel_edit.rs:105`) | inside: `management_role_on` | yes |
| CreateRoom / Add / RemoveRoomMember | `create_room` / `change_room_roster` (`room.rs:137`, `:224`) | inside | no; own transaction through `begin_room_write` |

Facts the gate relies on:
- Lock prefix: `begin_department_write` (`department.rs:229`) runs `company_level_authority::start` (actor `users FOR
  SHARE`, 1 s lock and 5 s statement timeouts), then `lock_team` (`companies FOR NO KEY UPDATE`, the actor's
  principal and root membership `FOR UPDATE`). Every owner above except the skill writes takes
  `companies FOR NO KEY UPDATE`, directly or through `authorize_person_with_locks` (`workflow/authority.rs:72`).
  Within one transaction those locks are re-entrant.
- Unit creation provisions the memory namespace (`lifecycle.rs:153`). It also provisions the own desk at the unit's
  slug (`provision_department_desk_on`, `workflow/provisioning_department.rs:51`), after the lead and sponsors.
- `department_administration_events.operation_id` (`init_schema.sql:18092`) comes from the transaction-local setting
  `openbot.administration_operation`. `audit::record_on` uses it, or sets a random one, so every event in a
  transaction already shares one id. `UNIQUE (company_id, operation_id, principal_id, department_id, role)`.
  Member and room events carry a NULL role, so they never collide. Role events collide only if one apply touches
  the same principal, unit and role twice, which the planner never does: a replacement is one assignment, and
  clears are of holders the document drops.
- The agent save keeps a binding's row id when the alias and choice are unchanged (`agent_authoring/choices.rs`,
  `agent_capability.rs:47`).
- The sponsor limit is `department.sponsor_limit` (16, `roles.rs:126`).
- `MAX_COMMAND_KEY_BYTES` = 128 (`src/application/workflow/provisioning.rs:280`).
- `workflow_provisioning_commands` replays by (company, key) under the caller's company lock: same digest returns
  the stored result, another digest is a conflict.

## Gate 10B-P03-D1 r1 (2026-11-29)

### D1.1 Application record (03A)

`blueprint_applications` in the init schema:
- **Identity:** `company_id` (FK companies `ON DELETE CASCADE`), `id uuid`, PK `(company_id, id)`.
- **Target:** `target_unit_id uuid NOT NULL` and `target_label jsonb` (`department_audit_label`), with no FK to
  departments.
- **Origin:** `origin text CHECK IN ('person','agent')`.
- **Actor:** `actor_principal_id uuid NOT NULL` and `actor_label text` (≤ 255, no FK), plus `acting_role text CHECK
  valid_acting_role`. The acting role is the actor's management role on the target.
- **Replay:** `command_key text` (1–128 octets), `command_fingerprint text` (`^[0-9a-f]{64}$`), and
  `UNIQUE (company_id, command_key)`.
- **Digests:** `document_digest` and `plan_digest` (both `^[0-9a-f]{64}$`).
- **Summary:** `summary jsonb` with `jsonb_typeof = 'object'`, `summary->>'version' = '1'` and
  `octet_length(summary::text) ≤ 1048576`.
- **`created_at`.**
- **Agent columns** (written by p05, shaped now): `run_id`, `invocation_id`, `proposer_principal_id`,
  `proposer_label`. A CHECK requires all four when `origin = 'agent'` and none when `origin = 'person'`.
- **Immutability:** a trigger refuses UPDATE and DELETE, like `department_administration_events`. A company delete
  cascades; the trigger admits the cascade the way the events table does.

Summary v1 is `{"version": 1, "operations": [{"op": <kind>, "unit"?: <slug or id>, "slug"?: <slug>}]}`: kinds and
slugs only, no prompt text, at most `MAX_PLAN_OPERATIONS` entries. It is decoded fallibly by version
(`src/adapters/persistence/AGENTS.md`).

### D1.2 Port and command (03B.1)

- **Port:** `BlueprintApply::apply(ApplyCommand) -> AppResult<Result<Application, ApplyRefusal>>`.
- **Command:** `ApplyCommand { company, actor: WorkflowActor, origin: ApplyOrigin::Person, target, source, encoding,
  plan_digest, key, spam: PublicIngressPolicy }`.
- **Spam policy:** `spam` is the deployment's spam-scanning state, resolved by the use case. The owner check
  `check_public_ingress` is application-layer configuration and persistence cannot read it.
- **Agent actor:** a `WorkflowActor` that is not a person is refused with `Forbidden` before any lookup.
- **Refusals:**
  - `ApplyRefusal::Stale { plan_digest }` (fresh digest).
  - `Refused(Refusals)`: the document no longer plans.
  - `KeyConflict`.
  - `Operation { index, op, error: AppError }`: an owner refused step `index`.
- **Entry point:** `apply_on(tx, command)` is the persistence entry point p05 reuses inside its action transaction.

### D1.3 Protocol (03B.2–7)

1. **Use case:** `require_management(Unit(target))` returns 404 to a non-manager, as preview does. Then parse, take
   the document digest, check the key length, and call the port.
2. **Lock prefix:** `begin_department_write(actor)`, the strictest existing prefix. Every owner re-takes these
   locks re-entrantly, so there is one order: actor account, then company row, then the actor's principal and root
   membership, then whatever each owner takes in step order.
3. **Replay:** under the company lock, look up `blueprint_applications` by `(company, key)`. The fingerprint is
   sha256 of canonical `{format_version: 1, origin, actor, target, document_digest, plan_digest}`. Same fingerprint
   returns the stored application with no other read; another fingerprint is `KeyConflict`. A concurrent same-key
   apply waits on the company lock and then sees the row. The unique key is the backstop.
4. **Pre-lock:** lock the document's named skill rows `FOR UPDATE` (`company_id`, `slug = ANY`). Skill writes are
   the only writes in the table above that do not take the company lock. With this, a product skill edit in flight
   commits before the read, and one that starts later waits for the apply.
5. **Re-plan:** read inputs with `blueprint_plan::read` on this transaction, then run `plan::plan`.
   - Refusals → `Refused`.
   - A digest different from the command's → `Stale`, carrying the fresh digest.
   - Every other writer of a row the plan reads takes the company lock (or, for skills, step 4's row lock), so the
     read is the state the operations act on.
6. **Savepoint:** open a savepoint, then
   `set_config('openbot.administration_operation', <application id>, true)`. Every events row the apply writes now
   carries the application id (03A.3), and the setting rolls back with the savepoint.
7. **Steps:** run in plan order. Each step is one call to `apply_step(tx, &mut Bound, &Step) ->
   AppResult<StepOutcome>`. `Bound` maps each `New(slug)` ref to the id its create returned. A step's error rolls
   back to the savepoint and returns `Operation { index, op, error }`.
8. **Record:** insert the application row with the summary. On the HTTP path, commit on success and roll back on
   any refusal.
9. **Empty plan:** writes the application row only. It is the record that a person applied this document, and
   replay needs it.

### D1.4 Operations and owners (03C; the owner function is the authority)

Where the authority check (and its audit write) sits in a caller that opens the transaction, that caller's body is
extracted into an `_on(tx, actor, ...)` function that both the existing caller and apply call (03C.5). Nothing is
copied.

| Step | Owner apply calls | Extraction |
| --- | --- | --- |
| RestoreUnit | new `department::restore_unit_on` | body of `PostgresDepartments::restore` (`department.rs:674`) |
| CreateUnit | new `department::create_unit_on(tx, templates, actor, company, id, write, lead)` | body of `create` (`:603`); id is a new uuid |
| UpdateUnit | new `department::update_unit_on` | body of `update` (`:625`), without the move (the plan never moves) |
| ArchiveUnit | new `department::archive_unit_on` with `OpenWork::Refuse` | body of `archive` (`:660`) |
| Add / RemoveMember | new `department::add_member_on` / `remove_member_on` | bodies of `add_member` / `remove_member` (`:744`, `:769`) |
| AssignRole / ClearRole | `assign_department_role_on` / `clear_department_role_on` | none. `DepartmentRoleRemoval` passes no successor; the plan's order needs none (p02 r2.3) |
| SetBudget | `unit_budgets::set_on` / `clear_on` | none |
| CreateSkill / UpdateSkill | new `skill::create_company_skill_on` / `update_company_skill_on(tx, actor, ...)` | the use case's `SkillWrite::normalize` (pure) plus `insert_skill` / `update_skill` on the transaction. The persistence recheck is `management_role_on(Unit(owner))`, the rule the use case applies through `manages_unit`. The trait methods call the same helpers |
| CreateAgent | `create_agent_on` with name, slug, description, prompt, model and unit, then the save-and-publish below for tools, skills, `native_permissions` and `open_to_public` | none for create |
| UpdateAgent | new `agent_authoring::save_and_publish_company_agent_on(tx, SaveCompanyAgent)` | the body of `save_company_agent` (`agent_authoring/mod.rs:40`), then `LockedAgentPublication::lock(tx)` and publish, in one transaction (03C.2). The save and publish commands call the extracted parts. The write is the live agent with the changed fields, at the read's `draft_revision`. Tools pass as the choices `choices::resolve` takes; a `Kept` tool names its live binding, so its row id survives (10B-C002 item 3). Validations are the owner's: `AgentWrite::normalize`, `model_preparation::validate_model_selection` with connections read on the transaction, and `check_public_ingress` from `spam` (r2.7: apply reports the interlock as the step's refusal; plan does not) |
| CreateDesk | new `channel::create_channel_on(tx, actor, ...)` | body of `ChannelPersistence::create` (`channel.rs:340`) |
| UpdateDesk, UpdateRoom, SetUpOwnDesk | `update_channel_on` | none. SetUpOwnDesk edits the desk the unit's creation provisioned, found from its provisioning record |
| CreateRoom, Add / RemoveRoomMember | new `room::create_room_on` / `change_room_roster_on` | bodies of `create_room` / `change_room_roster` (`room.rs:137`, `:224`); `begin_room_write` stays the commands' entry |

Contract dispositions (10B-C002):
- **Item 4, sponsor limit (S1):** the owner's `department.sponsor_limit` is the step's refusal, and nothing is left
  behind.
- **Item 5, room roster (S2):** CreateRoom with no roster, followed by AddRoomMember steps, each a roster change.
  These are not folded.
- **Item 6, spam interlock:** apply reports it, as above.

### D1.5 Stack (03B.8)

- `apply_step` is the only loop body. Planning and the summary are synchronous.
- The calls that descend into publication, template compilation, desk provisioning or `follow_lead` (create unit,
  roles, create agent, save-and-publish) are `Box::pin`ned at the `apply_step` seam, with a comment.
- Measure with `scripts/stack-frames.sh` before and after. `scripts/stack-budget.sh` must pass at 2 MiB with
  `STACK_BUDGET_KIB` unchanged.

### D1.6 Route (03D)

`POST …/departments/{department_id}/blueprint/apply` takes `{document, plan_digest, key}` as JSON. `document` is the
source text and `encoding` is `json` or `yaml` (default `json`). The body is bounded like the plan route.
Responses:

| Outcome | Status and body |
| --- | --- |
| Success | `200 {application, operations: summary.operations, replayed}` |
| Non-manager | `404` |
| Stale | `409 blueprint.stale` with `plan_digest` |
| Key conflict | `409 blueprint.key_conflict` |
| Plan refusals | `422 blueprint.refused` with the list |
| Step refusal | the owner's status and code, with `operation` (index and kind) |

### D1.7 Failure behavior

- Each failure path ends in one of the D1.2 refusals or a propagated `AppError`, and leaves nothing behind (savepoint
  or transaction rollback).
- A lock wait past the 1 s lock timeout or a deadlock aborts the apply whole. That is the race outcome 03E accepts.
- The plan guarantees that every precondition an owner checks (active parent, roster bound, model reach, MCP review)
  was true at the read; an owner refusal after that is a defect or a lockless writer, and it is still all-or-nothing.

### D1.8 Verification plan

- `blueprint_apply_`:
  - Through apply, each step kind leaves the rows its own use case leaves. Each test compares with the same write
    through the product path.
  - An injected late failure (a step whose owner refuses, after a create unit, create agent and create skill) leaves
    no unit, agent, principal, revision, skill, desk or events row.
  - An empty plan writes only the application row.
  - Sponsor limit (S1) and the spam interlock refuse the step.
- `blueprint_apply_authorization_`:
  - Roles: owner, root admin, target lead, parent lead, sibling lead, member, stranger, and an agent `WorkflowActor`
    (Forbidden before any lookup).
  - The document needs different managers: a role change at the target needs the parent, while members, skills and
    agents need the target.
  - A persistence call through `apply_on` with the use case skipped is refused by the owners.
- `blueprint_apply_idempotent_`: same key and fingerprint replays with no new rows; same key with another document
  is a key conflict.
- `blueprint_apply_competing_`: the five 03E cases, each with two real concurrent transactions (two pool connections,
  barrier):
  1. One key, two applies: one application, and both callers see it.
  2. The same new slug: one commits, the other is stale or a conflict and leaves nothing.
  3. A product edit between plan and apply: a touched field (a skill's instructions, a unit's name) is stale; an
     untouched entity commits.
  4. The actor's role is removed while the apply waits for the lock: refused whole, or committed under the old role.
  5. An archive of the target racing the apply: one of the two is refused.
- `blueprint_roundtrip_`: export a unit holding every carried kind with every field set, apply it in a second company
  from `own_database`, export again and compare. The test destructures each write type without `..`, beside p01's
  exclusion list (01A item 8).
- `blueprint_application_record_`: one row per apply with actor and acting role; the events rows share its id;
  UPDATE and DELETE are refused; the agent-column CHECK holds.
- Per-batch focused checks: those families, plus every existing test of each extracted owner (department, skill,
  agent save and publish, channel create, room), run by name filter. Stack budget at 2 MiB. fmt and clippy. A
  fresh-schema reset (`scripts/reset-db.sh --all`), then `\d blueprint_applications`.

## Gate 10B-P03-D1 r2 — changes from r1 (2026-11-29)

### r2.1 Step authority matches the owner (R1-F1; amends the accepted p02 planner)

Owner facts, checked against the code:
- `update` checks `require_parent_management_on` (`department.rs:91–99`, `:625`).
- `root_role_authority_on` (`department/root.rs:4–40`) requires the company **owner** for a role at the root and
  refuses everyone else. A root admin manages the root but is not the owner.

Changes:
- `UpdateUnit` takes the structural authority: the parent's, or `Root` for the root. It is no longer
  `Unit(unit)` (`plan/units.rs:124–132`).
- A role step at the company root takes a new `Authority::Owner`.
- `plan::permitted` takes the viewer as `Viewer { managed, owner }`. Preview computes `owner` from
  `management_role(actor, company, Root) == Some(Owner)`.
- `authority` is in the plan digest, so plan digests change. Notice `10B-C002` r2 records this. p03's batch review
  covers the planner edit, which invalidates p02's acceptance for `plan/units.rs`, `plan/roles.rs`, `plan/mod.rs` and
  `preview.rs` only.
- Every other step was checked against its owner and needs no change:

| Step | Authority | Owner check |
| --- | --- | --- |
| CreateUnit | `Unit(parent)` | `create`: management of the parent |
| Restore / Archive | structural | `require_parent_management_on` |
| Members, skills, desks, rooms, budgets | `Unit(unit)` | management of the unit |
| Roles below the root | the parent's | `root_role_authority_on` |
| CreateAgent | `Unit(unit)` | `authorize_target_on` on the placement |
| UpdateAgent | `Agent` | `authorize_target_on(Agent)` |

- D1.8 gains `blueprint_apply_authorization_permitted_matches_apply`: for the owner, root admin, target lead and
  parent lead, each step kind's `permitted` in the preview equals whether apply of a document holding only that step
  commits.

### r2.2 How long an apply holds the company lock (R1-F2)

- **Deadline:** `APPLY_DEADLINE` = 10 s of wall clock from the prefix. It is checked before each step; past it, the
  apply rolls back and returns `ApplyRefusal::Deadline`, which is `422 blueprint.too_large` ("apply part of the
  document first").
  - The bound is on time, not on step count: a step's cost varies by kind, and the plan bound
    (`MAX_PLAN_OPERATIONS`) still caps the count.
  - The waiters' 1 s lock timeout is the product's existing contract for any company write. The deadline is what
    keeps the apply from holding it unboundedly.
- **Owner-set bounds:** some owners set the transaction's own bounds (`update_channel_on` resets `lock_timeout` and
  `statement_timeout`). Before each step, apply re-asserts the prefix's values through the constants
  `company_level_authority::start` uses, exposed rather than repeated. A later step therefore never runs under a
  bound an earlier owner chose.
- **Agent authoring's 5 s `bounded`** wraps the product command, not the extracted `_on`. Inside apply, the deadline
  bounds it.
- **What a waiter sees:** a company-lock wait past 1 s is SQLSTATE `55P03`. At apply's prefix that maps to
  `409 blueprint.busy` (retryable).
  - 03E.1 then holds as "both callers see one application": the second sees it on the wait, or on its retry with
    the same key, which replays.
  - The competing test covers both: a wait under 1 s, and a holder over 1 s answered by busy, then a replay.
- **Measurement:**
  - A timed test records apply durations for the round-trip fixture and for a 300-member replacement, with the
    company-lock hold time, in the B1 checks.
  - Each role step's company-wide `follow_reviewers::refresh_on` is the expected cost.
  - Batching it is not done without that measurement (src/adapters/persistence/AGENTS.md, performance from
    evidence).

### r2.3 Agent creation (R1-F3; replaces D1.4's CreateAgent row)

- **Call:** apply calls `create_company_agent_on` (`company_agent.rs:69`, `pub(crate)`), not the builder's
  `create_agent_on`. That is the function the product's agent create (`CompanyAgentService::create_on`,
  `company_agent.rs:310`), onboarding and the builder all call.
- **Arguments:** `id = Uuid::new_v4()`, an `AgentWrite` built from `NewAgent` (name, slug, description, prompt,
  pinned model, `native_permissions`, `open_to_public`), and `AgentCreationPlacement::Complete` in its unit.
- **Authority:** inside, through `insert_company_agent_identity_on` → `authorize_target_on`.
- **What it provisions:** the identity, the principal and its address, model resolution, the agent's native workflow
  and binding (`provision_agent_workflow_on`), and the placement. That is what a product-created agent has, and p01's
  export of product-created agents (the launch fixture) already plans back to empty, so those rows round-trip.
- **Tools and skills** follow through the save-and-publish of D1.4 in the same transaction, when the document states
  any.
- The builder's invocation-derived id and its `Provisioned` mapping stay the builder's.

### r2.4 Writers that do not take the company lock (R1-F4; corrects the trace fact)

- **Corrected fact:** skills, and person address renames (`rename_person_address`, `user.rs:211`, which hold only the
  principal row), write rows the plan reads without the company lock.
- **Skills** are pre-locked (D1.3 step 4).
- **A rename** changes neither an id a step carries nor anything a step writes. A new desk, room or agent whose
  address a concurrent rename takes fails the owner's unique insert; that is a step refusal, and everything rolls
  back.
- The rename race is listed as **not exercised**.

### r2.5 Empty plan, and what a valid plan still meets (R1-F5)

- **Correction to `03-apply.md`'s focused check** "an empty plan writes nothing": an empty plan writes only its
  application row. 03A.1 wants one row per applied document, and replay needs it. The `blueprint_apply_` check
  asserts exactly that row and nothing else.
- **D1.7 is reworded:** the plan does not guarantee the owner accepts. A valid plan can still meet owner refusals:
  - open work at archive (`OpenWork::Refuse`);
  - the sponsor limit;
  - the spam interlock;
  - a provisioning built-in the owner adds;
  - publication validity;
  - the uniqueness races above.

  Each is a step refusal, and nothing is left behind.

### r2.6 Optional suggestions (R1-S1–S3): all taken

- **S1:**
  - An owner's `BadRequest`, `Conflict`, `Forbidden` or `NotFound` is `ApplyRefusal::Operation`, a refusal p05
    records in its receipt.
  - Any other error (`Internal`, database, the lock timeouts after the prefix) propagates as `Err`; nothing commits.
  - The deadline is `ApplyRefusal::Deadline`.
- **S2, publication:** the agent's whole draft is published, including earlier unpublished draft edits. The plan
  compares against the draft, so the preview shows the document's changes against what will be published, and an
  unpublished edit outside them is published unchanged. Recorded, not changed.
- **S2, operation-id setting:** `apply_on` clears it (`set_config(…, '', true)`) after releasing the savepoint, so
  p05's later writes in the same action transaction get their own id.
- **S3:** `blueprint_apply_` pins that a `Kept` tool's binding row id is the same after an apply that changes another
  field of the agent.

## B1 implementation progress (2026-11-29)

Done, each building:
- r2.1 planner authority: `Authority::Owner`; `UpdateUnit` takes the structural authority;
  `plan::Viewer {managed, owner}`; preview computes `owner` through `management_role(Root)`. Tests updated: the
  plan_tests digest/permitted test now asserts a parent-manager rename and an owner-only root role; the route test
  marks `create_skill` true and `assign_role`/`update_unit` false for the lead. 63 blueprint tests pass.
- Schema `blueprint_applications` in the init schema, verified with `\d` on a recreated
  `openbot_p09p01_mac02_test`. Only that scratch test database was dropped and recreated: `scripts/reset-db.sh`
  sources `.env`, which names another database, so it was not run.
- Extractions:
  - `department.rs`: `create_unit_on`, `update_unit_on`, `archive_unit_on`, `restore_unit_on`, `add_member_on`,
    `remove_member_on`, with the trait methods calling them; `begin_department_write` is `pub(crate)`.
  - `company_level_authority::bound_statements_on`, shared by `start` and apply.
  - `skill.rs`: `create_company_skill_on` and `update_company_skill_on`, with the `management_role_on(Unit)` recheck.
  - `channel.rs`: `create_channel_on`.
  - `room.rs`: `room_authority_on`, `create_room_on`, `change_room_roster_on`.
  - `agent_authoring`: `save_company_agent_on`.
  - `agent_publication`: `publish_current_on`.

Implementation refinements:
1. **Busy at the prefix.** `company_level_authority::database` already maps 55P03, 57014 and 40P01 to `409
   Conflict` "Team access is busy or changed; retry the request." Apply reuses that instead of adding
   `blueprint.busy`: same status, same meaning (r2.2).
2. **No `ApplyOrigin` field yet.** `WorkflowActor` holds only a user id, so an agent cannot be an apply actor by
   type. The agent-actor refusal of 03B.1 holds without a lookup. p05 adds the agent origin with its proposer.
3. **Owners that take whole writes.** Apply builds `AgentWrite` from the stored agent (`avatar_url`, `skill_ids`,
   etc.) plus the step's changes, and `ChannelWrite` from the live channel plus the changes. The
   `participant_emails` mapping is export's reversed: the allowlist, plus `PUBLIC_PARTICIPANT` for public access.
   Tool assignments name the previous binding whenever its alias and `AgentToolChoice::from_source` equal the
   step's choice, so `choices::resolve` keeps the row (S3). A `Kept` tool takes its live binding's choice.
4. **Validations are the owners'.** `AgentWrite::normalize`, `model_preparation::validate_model_selection` over
   `company::model_connections_on`, `SpamScanning::check_public_ingress` (the command carries `SpamScanning`), and
   the skill insert's own `normalize`.

Also done:
- `src/adapters/persistence/blueprint_apply.rs`: `apply_on`, `run_on`, `apply_step` (every step kind), the record,
  replay, stale, deadline and operation id; `PostgresBlueprintApply` implements `BlueprintApply`.
- Port types in `ports/blueprint.rs`.
- `BlueprintUseCases::apply`, wired through `WorkflowServices::blueprint_apply` and `Config::spam_scanning`.
- Route `POST …/blueprint/apply` (`apply_blueprint`, `apply_refusal`), with body bound `APPLY_BODY_BYTES`
  (2 × `MAX_DOCUMENT_BYTES` + 4 KiB, since the document travels as a JSON string; `parse` bounds the document).

Refinement 5: **step-refusal codes at the route.** An `ApplyRefusal::Operation` answers with the owner's status and
code `blueprint.operation_refused`, plus `operation {index, op}`. A plan refusal is `422 blueprint.refused`, the
deadline `422 blueprint.too_large`, and stale or key conflict `409`.

See "Verification mapping" and "B1 checks" below.

### Verification mapping (criterion → test → decisive assertion)

`src/adapters/persistence/blueprint_apply_tests.rs` (database). Every test applies through the real owners.

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| 03B, 03C: each step kind through its owner, in one operation; re-plans to nothing | `blueprint_apply_creates_every_kind_in_one_operation_and_replans_to_nothing` | Kinds `create_unit`, `create_skill`, `create_agent`, `add_member`, `create_desk`, `create_room`, `add_room_member`, `update_unit` and `set_up_own_desk` are applied. Re-preview has 0 operations. Every new events row carries the application id. The row records the owner principal and `acting_role = owner`. The new agent has at least 2 revisions (created, then published with its tools) |
| 03B.5: all or nothing | `blueprint_apply_a_late_refusal_leaves_nothing_behind` | `SpamScanning::Unavailable` with `open_to_public` gives `Operation {op: create_agent}`. After a unit and a skill were created, counts of departments, skills, agents, principals, channels, events, applications and revisions are unchanged |
| 03B.7, r2.5: replay, key conflict, empty plan | `blueprint_apply_idempotent_replays_the_same_document_and_refuses_another` | An empty plan writes no events. The replay returns the same id with `replayed`. Another document under the key is `KeyConflict`. One row |
| 03B.3, 03E.3: stale vs untouched | `blueprint_apply_a_product_edit_between_plan_and_apply_is_stale_unless_untouched` | An untouched create commits. A charter edit gives `Stale` with the fresh digest, equal to a new preview's |
| 03D.2, 06: authority per step | `blueprint_apply_authorization_each_step_needs_its_owners_manager` | The lead's skill commits. The lead's charter is marked `permitted: false` and refused as `Operation {op: update_unit}`. A stranger is `NotFound` |
| r2.1: preview mark equals apply | `blueprint_apply_authorization_permitted_matches_apply` | For owner, admin, parent lead and target lead, and for a skill, a charter and a reviewer at `sub`: `permitted == applied.is_ok()`. A root role: admin false and refused, owner true and committed |
| 03E.1 | `blueprint_apply_competing_one_key_twice_makes_one_application_both_callers_see` | Concurrent applies return the same id; exactly one is `replayed`; one row |
| 03E.2 | `blueprint_apply_competing_two_creates_of_one_slug_commit_once` | One commits, the other is `Stale` or `Operation`. One `crew`, one row |
| 03E.4 | `blueprint_apply_competing_a_role_removed_while_waiting_refuses_the_apply_whole` | A holder clears the lead under the prefix and notifies; the apply waiting on the lock is refused (`NotFound` or `Operation`); no skill |
| 03E.5 | `blueprint_apply_competing_an_archive_racing_the_apply_refuses_the_apply` | The holder archives under the prefix; the apply is `Refused` with `unit.archived`; the charter is unchanged |
| S3 | `blueprint_apply_keeps_a_kept_tools_binding_row` | Binding row ids are equal after renames that keep the tool by name and restate it as the same built-in |
| 03A immutability | `blueprint_application_record_refuses_update_and_delete` | UPDATE and DELETE are refused as immutable |
| 03 round trip | `blueprint_roundtrip_an_export_applied_in_a_second_company_exports_the_same` | Applied in a second company on `own_database`, the re-export equals the export, with the member address substituted |
| 01A item 8 | `blueprint_roundtrip_every_write_field_is_carried_or_excluded` | Compile-time destructuring without `..` of `DepartmentWrite`, `AgentWrite`, `ChannelWrite` and `SkillWrite` |
| r2.2 measurement | `blueprint_apply_timing_a_three_hundred_member_replacement_stays_inside_the_deadline` | 300 removals in ≈ 1.06 s, under `APPLY_DEADLINE`. The round trip: 12 steps in ≈ 0.58 s |

Planner and route tests updated for r2.1: `blueprint_plan_digest_excludes_the_viewer_mark_and_skipped_units` and
`blueprint_plan_authorization_marks_what_the_viewer_cannot_do_and_hides_the_unit`.

Not exercised:
- The apply route over HTTP: the use case is tested, but `apply_refusal`'s status mapping is not.
- `ApplyRefusal::Deadline`: only a plan running past 10 s reaches it.
- The person-address rename race (r2.4).
- The sponsor limit (S1) through apply.
- The prefix's busy `409` (the product's existing mapping).
- `scripts/stack-frames.sh` "before" numbers: no pre-change binary was kept. Only the after-change frames and the
  2 MiB stack budget are recorded.

Measured fact: a 300-member replacement holds the company lock for about 1.06 s, longer than the 1 s other writers
wait, so they may report busy during such an apply. This is within r2.2; batching the per-step grant sync waits for
production evidence.
- The route test `blueprint_apply_authorization_route_applies_answers_stale_and_hides_the_unit` covers
  `apply_blueprint` and `apply_refusal` for `200`, `409 blueprint.stale` with the fresh digest, and the non-manager's
  `NotFound`. That removes the first not-exercised item above, except for the other refusal statuses.

### B1 checks (2026-11-29)

Environment: `DATABASE_URL=postgres://mac02@localhost:5432/openbot_p09p01_mac02` (tests use `…_test`, recreated
fresh for the schema edit), `CARGO_TARGET_DIR=…/scratchpad/target-b3`, toolchain 1.95.0.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Blueprint tests | `cargo +1.95.0 test --locked --offline --lib -- blueprint_` | 78 passed (63 from p01/p02, 14 apply tests, 1 apply route test) | `logs/b1-blueprint-tests.txt` |
| Test list | `… -- blueprint_ --list` | 78 | `logs/b1-blueprint-list.txt` |
| Extracted owners' families | `cargo +1.95.0 test --locked --offline --lib -- department room channel skill agent_authoring agent_publication company_agent provisioning unit_budget` | 1408 passed, 0 failed, 10 ignored (719 s) | `logs/b1-owner-tests.txt` |
| Stack budget | `PATH=…1.95.0…/bin:$PATH bash scripts/stack-budget.sh --offline -- blueprint_` | exit 0; 78 passed at 2 MiB; `STACK_BUDGET_KIB` unchanged | `logs/b1-stack-budget.txt` |
| Stack frames | `bash scripts/stack-frames.sh <lib test binary> 8` | `apply_step` 84 KiB, `apply_on` 22 KiB; no "before" binary kept | `logs/b1-stack-frames.txt`, `logs/b1-stack-frames-all.txt` |
| Format | `cargo +1.95.0 fmt --all -- --check` | exit 0 | `logs/b1-fmt.txt` |
| Clippy | `cargo +1.95.0 clippy --locked --offline --lib --tests` | exit 0; the 10 baseline warnings, none in changed files | `logs/b1-clippy.txt` |
| Schema | `psql -d openbot_p09p01_mac02_test -c '\d blueprint_applications'` | the columns, checks, PK, UNIQUE and trigger of D1.1 | (shown in the session) |

`.sqlx` is not affected: blueprint SQL uses runtime queries. `cargo sqlx prepare` and the full suite belong to the
plan's final gate (p07).

## B1-R1 corrections (2026-11-29)

| ID | Correction | Evidence |
| --- | --- | --- |
| F1 (medium) | Every channel write apply makes (`CreateDesk`, `UpdateDesk`/`UpdateRoom`, `SetUpOwnDesk`, `CreateRoom`) first passes `use_cases::channel::check_spam_interlock`, now `pub(crate)`, the same copy the channel use case runs. Confirmation is always `false`: a blueprint carries none. The check is in `blueprint_apply/channels.rs` (`interlock`, called from `create_desk`, `create_room` and `update_on`) | `blueprint_apply_a_public_desk_needs_spam_scanning_like_the_product`: with `SpamScanning::Unavailable`, a public desk create and a members-to-public update are each `Operation {op, error: BadRequest("Spam scanning…")}` and no public desk is added; with `Available` both apply |
| F2 (low) | `blueprint_apply.rs` (1,183 lines) is now the directory module `blueprint_apply/`: `mod.rs` (356: port, `apply_on`, `run_on`, dispatch), `units.rs` (226), `skills.rs` (107), `agents.rs` (304), `channels.rs` (316) and `record.rs` (178). `apply_step` is now a synchronous dispatch of about 90 lines, one arm per kind, each returning that step's boxed future | `b1r2-stack-frames.txt`: `apply_step` 19 KiB, down from 84 KiB as a future; `apply_on` 15 KiB, down from 22. The largest apply frame is `agents::save_and_publish_on`, 16 KiB. Stack budget passes at 2 MiB |
| F3 (low) | `channels::channel_on` reads `WHERE channel.company_id = $1 AND channel.id = $2` | Covered by every desk test (`creates_every_kind`, the public desk test, `permitted_matches_apply`) |
| F4 (low) | (a) `permitted_matches_apply` now plans 13 documents per viewer, covering 15 kinds (listed below), and asserts that the set of planned kinds is exactly those 15 and that `permitted` is `all(...)` over every operation of the document. (b) The busy case is a new test. (c) The deadline is a new test: `apply_on` takes `locked_at` (the instant the prefix was taken, set by its caller), so a test can start past `APPLY_DEADLINE` | `blueprint_apply_authorization_permitted_matches_apply`, `blueprint_apply_competing_a_holder_past_the_lock_bound_answers_busy_then_the_retry_applies` (holder 1.6 s → `is_busy`, nothing recorded; retry applies; next replays the same id), `blueprint_apply_competing_past_the_deadline_refuses_before_the_next_step` (`Deadline`; the operation-id setting reads `""` after the savepoint rollback; no record on the apply's transaction) |
| S1 (optional, taken) | `company_level_authority` names its busy text once (`BUSY`) and exposes `is_busy`. `run_on` propagates a step's busy as an error, which is the prefix's 409, instead of reporting it as an operation refusal | Code path only; listed below as not exercised |
| S2 (optional, taken) | `apply_on` checks `management_role_on` for the target immediately after the replay check, before any read, plan or digest | The existing authorization tests (stranger `NotFound`) |

The `permitted_matches_apply` kinds are `add_room_member`, `archive_unit`, `assign_role`, `create_agent`,
`create_desk`, `create_room`, `create_skill`, `create_unit`, `restore_unit`, `set_budget`, `set_up_own_desk`,
`update_agent`, `update_desk`, `update_skill` and `update_unit`. A unit-authority step in a target the viewer manages
is always theirs, so only `update_unit` and `assign_role` are seen refused, along with the root roles. Not in the
matrix: `add_member` and `remove_member`, because stating `members` replaces the set and agents placed by earlier
documents would be removed. Also not in the matrix: `clear_role` and `remove_room_member`. All four go through the
same `permitted` and the same owner, and are applied in other tests (`creates_every_kind`, `timing`, the role race).

The moved tests: the five `blueprint_apply_competing_*` tests and `holding` moved to
`blueprint_apply_competing_tests.rs`, mounted from `department_tests.rs`, so `blueprint_apply_tests.rs` stays under
1,000 lines. The discovered names before and after (`logs/b1r2-names-before.txt`, `logs/b1r2-names-after.txt`)
differ only by the three new tests; nothing was removed.

Not exercised after R1:
- The route's other refusal statuses: 409 `key_conflict`, 422 `refused`/`too_large`, and step refusals other than
  stale.
- A busy inside a step (S1): no test makes an owner's own statement hit 55P03.
- The person-address rename race (r2.4).
- The sponsor limit (S1 of p02) through apply.
- No "before" binary was kept for stack frames. The R1 numbers (84/22 KiB) stand in as "before" for the split.

### B1-R1 correction checks (2026-11-29)

Environment as in "B1 checks".

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Blueprint tests | `cargo +1.95.0 test --locked --offline --lib -- blueprint_` | 81 passed (78 plus 3 new) | `logs/b1r2-blueprint-tests.txt` |
| Test list | `… -- blueprint_ --list` | 81; diff against R1: +3, -0 | `logs/b1r2-blueprint-list.txt`, `logs/b1r2-names-before.txt`, `logs/b1r2-names-after.txt` |
| Touched owners | `cargo +1.95.0 test --locked --offline --lib -- company_level_authority company_invite use_cases::channel` | 67 passed | `logs/b1r2-owner-tests.txt` |
| Stack budget | `bash scripts/stack-budget.sh --offline -- blueprint_` | exit 0; 81 passed at 2 MiB | `logs/b1r2-stack-budget.txt` |
| Stack frames | `bash scripts/stack-frames.sh <lib test binary> 8` | `apply_step` 19 KiB, `apply_on` 15 KiB, `save_and_publish_on` 16 KiB | `logs/b1r2-stack-frames.txt`, `logs/b1r2-stack-frames-all.txt` |
| Format | `cargo +1.95.0 fmt --all -- --check` | exit 0 | `logs/b1r2-fmt.txt` |
| Clippy | `cargo +1.95.0 clippy --locked --offline --lib --tests` | exit 0; the same 10 baseline warnings, none in changed files | `logs/b1r2-clippy.txt` |

The R1 owner-family run (1,408 tests) stands: the extracted owners are unchanged since R1. The delta touches only
`company_level_authority.rs` (the `BUSY` constant and `is_busy`) and the visibility of `check_spam_interlock`.

## Acceptance (2026-11-29)

- B's PASS `10B-P03-B1-R2` (note `10B-P03-B1-R2-N1`) names digest `c8d3fadf…`. Root recomputed the same digest with
  the same exclusion, `plan/10-blueprints/phases/p03/docs`. No findings are open; F1–F4 are fixed, and S1 and S2
  are taken.
- Evidence: `logs/10B-P03-B1-R2.evidence.json` validates with 7 PASS.
- Coordination dispositions (r7):
  - 10B-C001 r2 is satisfied. p03 applies the v1 format the planner reads.
  - 10B-C002 r2 is satisfied item by item:
    1. Apply re-plans and compares digests.
    2. `Bound` binds `New` refs.
    3. A `Kept` binding keeps its row (`blueprint_apply_keeps_a_kept_tools_binding_row`).
    4. The sponsor limit is reported as the step's owner refusal (not exercised).
    5. Room members are applied as separate `AddRoomMember` steps.
    6. Apply reports the spam interlock through the owners' validations (agent and channel).
    7. The planner is unchanged.
    8. Made in the p02 planner and reviewed in B1.
- For p05: the contract is notice 10B-C003. `apply_on(tx, templates, command, locked_at)`; the caller commits or
  rolls back; a step's busy error propagates (`is_busy`).
