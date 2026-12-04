# 10B-P02 — Plan and diff

## Identity

- Plan `plan/10-blueprints/`, phase p02 (`02-plan-and-diff.md`), workflow implement-opus-reviewed-2_4, record root
  `plan/10-blueprints/phases/p02/docs/`.
- Root = author A: Opus 5.5 (`claude-opus-5-5`). Reviewer B: Fable 5.2 (reports effort low; medium unavailable,
  disclosed), agent `a3953935b8f2e5cc0` (same reviewer as p01).
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `964626c3`. Starts from the
  accepted p01 artifact `398eb855dde32effe9086c15ccb2eda97c33b880cb407748971b8bc2cb9e5a82` (uncommitted working tree;
  p01's files are prerequisites, not this phase's edits — the p02 batch diff is against that artifact).
- Authorizations: user "when this plan is complete, commit and start with next plan"; plan 10 decisions of 2026-11-28
  (README). No commit of plan 10 without the user's word.
- IDs `10B-P02-…`.

## Coordination

- `plan/10-blueprints/COORDINATION.md` r3. Notice `10B-C001` r2 targets p02 — acknowledged; its items apply here:
  (1) no unit `default_model`; (2) own desk is `unit.desk`, p02 refuses `desk` on a root and a `desks` entry at the
  own desk's address; (3) no `null`, clearing by values; (4) grants `builtin`/`mcp`/`existing`, plan resolves every
  `existing` against the target agent's live bindings and refuses the unresolved in one listing; (5)–(8) p01 format
  refinements. Carried from p01 acceptance: an MCP binding whose connection is soft-deleted must be refused at plan.

## Requirements

`plan/10-blueprints/README.md`, `02-plan-and-diff.md` batches 02A–02D and focused checks; `03-apply.md` 03B/03C (the
operation owners and authority this phase's operations name); AGENTS.md at root, `src/`, `src/application/`,
`src/adapters/`.

## Batches

- **B1 — 02A–02D as one batch**: target placement and identity, diff semantics and order, references and refusals,
  plan digest, preview route.

## Status

- Gate `10B-P02-D1` r3 PASS. B1 implemented; batch review `10B-P02-B1-R1` requested changes (F1–F4, S1, S2).
  All four findings are corrected, and S1 and S2 are recorded for p03. Recheck `10B-P02-B1-R2`: PASS at
  `dcbd7a1db891eac4dc4897d05bf0e3c2b96660145d0c4df6e9dd7cf5702192cc`.
- **Accepted in phase** 2026-11-29 by root: digest recomputed equal, manifest valid (5 PASS), notes, findings and
  dispositions saved, no open blocking finding, 10B-C001 r2 satisfied. Not integrated; the full suite runs at the
  plan's final gate.

## B1 architecture gate 10B-P02-D1 (r1, 2026-11-28)

Why a gate: `Operation`, `ChangePlan`, `plan_digest` and `Refusal` are the contract apply (p03) executes and
recomputes under lock and the builder (p05) shows for approval; the reference read is the second port method.

### D1.1 Placement
- `src/application/blueprint/operation.rs`: `Operation`, refs, `ChangePlan { operations, plan_digest }`,
  `Refusal { code, path, message }`, `Refusals { list, truncated }`.
- `src/application/blueprint/plan.rs`: `plan(document, target, inputs, origin) -> Result<ChangePlan, Refusals>` —
  synchronous, no persistence, no clock. The pure function takes the already parsed `Blueprint`.
- Port: `BlueprintReads::plan_inputs(company, target, &Names) -> AppResult<PlanInputs>` beside `unit_state`, one
  `REPEATABLE READ, READ ONLY` snapshot: the target subtree's `UnitState` (as p01 reads it) plus the lookups below.
  `Names` is collected from the parsed document (every slug it defines or references), so the read is bounded by the
  document bound.
- Use case `BlueprintUseCases::preview(actor, company, target, source, encoding)`; route
  `POST …/departments/{id}/blueprint/plan` beside the export route.

### D1.2 Plan inputs
- `state`: `UnitState` of the target (active subtree; archived descendants only as `ArchivedUnit`).
- `target`: the target `Department` and its ancestor chain (ids, slugs, archived) — for placement, reach and the
  "may define only inside the subtree" rule.
- Company name index, for the document's slugs only: `addresses` (slug → desk channel id or principal id + kind
  person/agent + agent id), units (slug → id, parent, archived, is_root), skills (slug → id, owning unit).
- References: active principals (person with root membership, or company agent) by address; MCP connections by slug
  (id, owning unit, enabled, deleted) with their available operations (name, version, remote name — the editor's
  availability rule in `agent_authoring/choices.rs::current_source`: operation not revoked, grant not revoked,
  connection enabled and not deleted); model connections (provider, models, owning unit, keyed) — the ready set of
  `ready_models_on`; live placements of every existing agent the document names (for reach and authority marks).
- `managed`: the viewer's `managed_units` (preview marks only).

### D1.3 Target and identity (02A)
- Document root placement exactly as 02A.2: `T`'s slug → `T`; a direct child of `T` → that child; unused by any unit
  and any address → new child of `T`; else `blueprint.conflict`.
- Identity is the slug: units by unit slug; desks, rooms, agents, people by address; skills by skill slug. A slug held
  by another kind is `blueprint.conflict` naming both.
- Inside/outside: a document unit that exists outside the subtree, or under another parent than the document states,
  is `blueprint.move_unsupported` (units cannot be re-parented); an existing desk, room or skill owned by another
  unit than the one stating it is `move_unsupported`; an existing agent written in the document that is not a member
  of any unit in the subtree is `blueprint.outside_target`; a desk/room/skill existing outside the subtree likewise.
  An agent written under a different subtree unit than it is a member of is not a move: it is a membership addition.
- A unit archived live may state only `slug` and `archived: false` (planning its restore); any other field or content
  is `unit.archived` ("restore it first"). `archived: true` on an active unit plans the archive; an archived target or
  an archived parent of a new unit is `unit.archived`.
- Root: `members` stated on the root unit is `blueprint.root_membership`; `desk` on the root is `blueprint.invalid`
  (it has none); a `desks` entry at a unit's own-desk address is `blueprint.conflict` ("state it under `desk`").

### D1.4 Operations (p02/p03 scope; p04 adds procedure, binding and schedule variants)
Refs name existing rows by id or new entities by slug: `UnitRef = Existing(id) | New(slug)`,
`PrincipalRef = Existing(id) | NewAgent(slug)`, `AgentRef = Existing{agent, principal} | New(slug)`,
`SkillRef = Existing(id) | New(slug)`, `DeskRef = Existing(channel) | OwnOf(UnitRef::New) | New(slug)`,
`RoomRef = Existing(channel) | New(slug)`. Every update carries `from` and `to` per changed field.
- Units: `CreateUnit {slug, parent, name, description, charter, escalation, kind, target_date, lead}`,
  `UpdateUnit {unit, fields}` (name, description, charter, escalation, kind, target_date), `ArchiveUnit {unit}`,
  `RestoreUnit {unit}`, `SetBudget {unit, period, from, to}` (`to: None` clears).
- Membership and roles: `AddMember`/`RemoveMember {unit, principal}`, `AssignRole {unit, role, principal, decider}`,
  `ClearRole {unit, role, principal}`; a decider change is clear-then-assign within the plan.
- Skills: `CreateSkill {unit, slug, name, description, instructions, required_tools}`, `UpdateSkill {skill, fields}`
  (files never touched).
- Agents: `CreateAgent {unit, slug, name, description, prompt, model, native_permissions, open_to_public, tools,
  skills}`, `UpdateAgent {agent, fields}`; `tools` are resolved grants — `Builtin {alias, tool}`,
  `Mcp {alias, connection, operation, reviewed_version, remote_name}`, `Existing {binding, alias}` — so a new reviewed
  version or a re-pointed alias changes the digest.
- Desks: `CreateDesk {unit, slug, settings}`, `UpdateDesk {desk, fields}` (slug only for an own desk; aliases, name,
  description, access + allowlist → `participant_emails`, enabled, third parties). Rooms: `CreateRoom {unit, slug,
  settings, roster}`, `UpdateRoom {room, fields}`, `AddRoomMember`/`RemoveRoomMember {room, principal}`.
- Each operation records its authority (`ManagementTarget` as 03C expects: parent for unit create/archive/restore and
  roles; the unit for members, desks, rooms, skills, budgets, unit fields; the placement unit for an agent create; the
  agent for an agent change).

### D1.5 What a document means (02B)
- Absent entity → create (a create states the fields the product requires: unit/agent/desk/room `name`, skill
  `name`/`description`/`instructions`; missing → `blueprint.invalid`); present → compare stated fields; equal →
  nothing. Unstated fields and unnamed entities are untouched; no variant deletes anything.
- Stated lists replace: members, reviewers, informed sponsors, an agent's tools and skills, aliases, allowlist, roster,
  budgets — each addition and removal is an operation. 02B.5: an agent written under a unit is added to that unit's
  stated `members` (or becomes a member when `members` is unstated).
- Clearing values: `""` → none (text, role holder), `inherit`, `none`, `default` as p01 parses them.

### D1.6 Order (02B.6)
Restores; units parents first; skills; agents (created placed in their unit); members; roles; desks and rooms (own-desk
updates after their unit); unit settings and budgets; archives last. Lead on creation: `CreateUnit.lead` is set when
the lead principal exists before the plan (the product's create-with-lead, which provisions the own desk with the
lead); a lead the plan itself creates (an agent written in the new unit) is a later `AssignRole` — the product's lead
change (`follow_department_lead_on`). Sponsors are always `AssignRole` ops: create assigns them through the same
`assign_department_role_on`. p03's round-trip test checks the result equals the product's.

### D1.7 Digest (02B.7)
`plan_digest` = hex SHA-256 over canonical JSON (ordered keys via `serde_json::Value`) of `{format_version,
document_digest, target, operations}`. Operations carry existing ids and replaced values, so a re-pointed slug or a
changed touched field changes it; an untouched entity does not appear and cannot. An empty plan is valid.

### D1.8 References and refusals (02C)
- Every name the document uses and does not define is resolved; every miss is one `blueprint.unknown_reference` with
  its path (people/agents, skills, MCP connection + operation, model `{provider, model}`, `existing` alias against the
  target agent's live bindings — an agent the document creates has none). Reach (07): a skill or connection an agent
  uses must be owned by a unit in the agent's resulting reach (its placements after the plan, and their ancestors;
  the root when it has none), mirroring `agent_reaches`; a sibling's is not found. A model must be in a keyed model
  connection (company-wide, as `ready_models_on`). A soft-deleted or disabled MCP connection does not resolve.
- Refusals collect up to 64 `{code, path, message}` with `truncated`; codes `blueprint.invalid`, `blueprint.conflict`,
  `blueprint.outside_target`, `blueprint.move_unsupported`, `blueprint.unknown_reference`, `blueprint.root_membership`,
  `unit.archived`; p05 adds the agent-origin codes. Parse errors stay the single `blueprint.invalid` of p01 (400).
- `origin`: `Person | Agent { own_unit, selected_agents }`; p02 defines both, implements no agent refusal (p05).

### D1.9 Preview route and response (02D)
- `POST …/blueprint/plan`; body is the document (JSON, or YAML when `Content-Type: application/yaml`), bounded at
  262,144 bytes before parsing (axum body limit on the route). `require_management(Unit(target))`, else 404.
  `plan_inputs` is one read-only snapshot.
- 200 `{plan_digest, operations, refusals, truncated, document_digest}`; with refusals, `plan_digest` is absent.
  Operations are a view: each with `authority` and `permitted` (viewer's managed set; an agent change is permitted when
  any of the agent's placements is managed); text fields returned whole when the before/after pair is under 64 KiB,
  else `{sha256, bytes}` for each side.

### D1.10 Failure behavior
Pure plan returns refusals, never panics; persistence errors are `AppError`; the route is read-only.

### D1.11 Verification plan
- `blueprint_plan_` (pure, inputs built in memory): create/update/no-op per kind; stated list replaces, unstated
  untouched; no removal of unnamed entities; archive and restore (and archived unit stating more refused); order;
  each root placement; conflict, outside-target, move, root restrictions; refusal bound and `truncated`; lead-on-create
  vs later `AssignRole`.
- `blueprint_plan_digest_`: equal inputs equal digests; a changed touched field, a re-pointed reference and a changed
  document change it; a change to an untouched entity does not.
- `blueprint_plan_roundtrip_`: for generated states (the p01 export builder and variations), `plan(export(state),
  inputs(state))` is empty.
- `blueprint_plan_references_` (database): every missing person, skill, connection, operation, model and `existing`
  alias reported together; ancestor skill resolves, sibling's does not; soft-deleted connection refused; archived
  target refused.
- `blueprint_plan_authorization_` (route): 404 for sibling lead, member, stranger, other tenant; a unit's lead sees
  operations needing the parent's manager marked `permitted: false`; YAML body accepted; over-bound body refused.
- Stack budget run of the `blueprint_` family at 2 MiB; templates (02C.1) are p04's (no binding operations here).

## Gate 10B-P02-D1 r2 — changes from r1 (2026-11-28)

Answers `10B-P02-D1-R1-F1`–`F4` and takes all of `S1`. Each item states which r1 text it replaces; r1 text not named
here stands. Facts were re-read in the owners: `department/roles.rs` (`assign_department_role_on` 7–38,
`assign_sponsor_on` 106–151, `clear_sponsor_on` 159–211, `write_role_on` 213+), `department/archive.rs`
(`archive_department_on` 261, `restore_department_on` 363), `company_agent.rs` (`resolve_model_on` 209,
`model_in_reach_on` 270), `unit_resources.rs::check_agent_model_reach_on` 339, `agent_authoring/choices.rs` 64/80,
schema `agent_reaches`/`unit_reaches`/`unit_default_model`.

### r2.1 Plan read (F1; replaces D1.1 "the target subtree's `UnitState` (as p01 reads it)" and D1.2 `state`)
- Plan never reads `UnitState` and never reuses the export read or its bounds. `plan_inputs(company, target, &Names)`
  is its own read in one `REPEATABLE READ, READ ONLY` transaction, keyed by `Names` (every slug the document defines
  or references, ≤ the document bounds), and reads **exactly the named entities, each with every live row behind
  every list the document can state for it**:
  - target `T` and its ancestor chain (id, slug, parent, archived, is_root);
  - each named unit that exists: its row, its ancestor chain (to decide inside/outside `T` and the parent the
    document states), all its members, all its role holders (role, principal, decider), its budgets, its own desk;
  - each named agent that exists: its row and settings, its tools (bindings with source and alias) and skills, and
    **all** its placements (members and role holdings, each with the placement unit's chain);
  - each named skill, desk and room that exists: its row with owning unit; a desk's aliases and allowlist; a room's
    whole roster;
  - the name index and references of D1.2 (addresses, MCP connections and operations, model connections, unit
    default models — r2.2).
- Each list is read one past the product bound that governs it — unit members and role holders
  `MAX_DEPARTMENT_ROSTER_ENTRIES` (500, `ports/department.rs:22`), room roster `MAX_ROOM_MEMBERS` (64), an agent's
  placements 1,000, an agent's bindings 1,000 — and a list over its bound refuses the whole plan with
  `blueprint.too_large` naming the entity and list. A plan is never computed on a cut list.
- Unnamed entities are not read, so the size of `T`'s subtree does not bound a plan: a 500-unit company accepts a
  one-unit document. The operation count is bounded: `MAX_PLAN_OPERATIONS` = 4,096; over it, `blueprint.too_large`.
- Inside/outside uses the chains read above (an existing unit is inside when `T` is on its chain; an existing agent
  when one of its placement units is inside), not membership in a subtree listing.

### r2.2 Models (F2; replaces D1.8 "A model must be in a keyed model connection (company-wide …)")
- A pinned `{provider, model}` resolves when the model is in the ready set (`ready_models_on`: enabled, keyed) **and**
  the provider's connection is owned by a unit in the agent's reach at the point the operation runs (r2.5) and in its
  final reach. Otherwise `blueprint.unknown_reference` at `…/model`, saying "outside this agent's reach" for a
  connection that exists but is not reached.
- `model: default` is resolved by plan to a pinned pair: `unit_default_model(company, U)` where `U` is the unit the
  agent is written under in the document (the creation unit for a new agent; the owner's create passes the placement
  department the same way). No default reaches → `blueprint.unknown_reference` at `…/model`.
  - `CreateAgent.model` always carries the resolved pinned pair, so the product's create pins exactly it.
  - On an existing agent `default` is equal when the live model is the pair `default` resolves to now, or the live
    model is unset; otherwise `UpdateAgent` sets the resolved pair (from → to). An export writes the live pinned
    pair (p01), so a round trip is empty either way.

### r2.3 Roles as the owner performs them (F3; replaces D1.4 "`AssignRole {unit, role, principal, decider}`,
`ClearRole {unit, role, principal}`; a decider change is clear-then-assign within the plan")
- `AssignRole {unit, role, principal, decider, replaces: Option<PrincipalRef>}` and
  `ClearRole {unit, role, principal}`. No successor field: the order below never needs one (proof under Removals).
- Lead: a change is one `AssignRole {role: lead, replaces: Some(old)}` — `assign_department_role_on` replaces the
  holder of a single-holder role in the same write ("A single-holder role replaces its current holder in this same
  transaction") and runs the lead-desk follow once. `lead: ""` with a live lead is one `ClearRole`.
- Reviewers: additions `AssignRole`, removals `ClearRole`.
- Sponsors (the document's stated set = `decider` plus `informed`):
  - Refused at plan (`blueprint.invalid`, path `…/roles/sponsors/decider`): a stated set that has holders and no
    decider (`decider: ""` with a non-empty `informed`), the owner's `needs_decider`. A decider also listed in
    `informed` is `blueprint.invalid` too.
  - A new decider `D` (not the live decider): `AssignRole {sponsor, D, decider: true}` — the owner demotes the live
    decider itself (`UPDATE … SET decider = false`), and assigning an informed sponsor again with `decider: true`
    promotes it (`decider = EXCLUDED.decider OR …`). This is ordered before every sponsor addition and removal.
  - Informed additions: `AssignRole {decider: false}`, after the decider assignment, so the owner's "first sponsor
    decides" rule (`decider || holders == 0`) can only apply to the stated decider.
  - Removals: `ClearRole` of each live sponsor the set drops, after the decider assignment and additions, informed
    ones first and a decider last. `clear_sponsor_on` asks for a successor only when other holders remain and the
    removed sponsor decides or none decides. With this order, while holders remain a decider exists (the stated one,
    assigned first) and is not being removed. When the set empties, the decider is the last holder. So no `ClearRole`
    needs a successor, and the old decider, demoted by then, is removed as an informed sponsor.
  - Unchanged decider with a changed informed list: additions, then removals; no decider operation.
- So every stated end-state the plan accepts is reachable by the owner's own steps, and the only unreachable one (holders
  without a decider) is refused at plan.

### r2.4 Archived units (F4; replaces D1.3 "A unit archived live may state only `slug` and `archived: false` …")
- A unit archived live:
  - `archived: true` (or `archived` unstated) with any other stated fields: **no operation**. The unit accepts no
    configuration, so nothing else it states is compared or applied, and its contents are not read beyond what
    proves they are inside `T`. The preview lists it under `skipped` (`{path, reason: "unit.archived"}`), outside the
    digest. A document that archived a unit therefore re-plans to empty for that unit (02B.8, p03 stale path).
  - `archived: false`: `RestoreUnit`, then its stated fields and contents are planned as for an active unit. The
    owner restores one unit at a time and requires an active parent (`restore_department_on`; children stay
    archived): restores run first, parents before children. An archived parent the document does not restore makes
    the child's `archived: false` `unit.archived` ("restore the parent first").
  - A child unit under an archived unit that the document does not restore: no operation (as above); a **new** unit
    under an archived parent is `unit.archived`.
- An active unit with `archived: true`: its stated changes are planned, then `ArchiveUnit` last (the owner archives
  the whole subtree). An archived target `T` is `unit.archived` unless the document's root restores it.

### r2.5 Reach and order (S1.1, and the order owners check reach in; replaces D1.6 and D1.8 reach text)
- An agent's reach is `agent_reaches`: every unit it is a member of **or holds a role in**, and their ancestors; the
  root when it has none. Role holdings count, so an agent that only leads a unit reaches it.
- Order: restores (parents first); unit creates (parents first); skills; agent creates (placed in the unit they are
  written under); member additions and role assignments (r2.3 order within a unit); agent updates; member and role
  removals; desks and rooms (own-desk updates after their unit); unit settings and budgets; archives last.
- An owner checks reach when it runs (the editor's `agent_reaches` availability; create's `model_in_reach_on` from
  the placement unit). So plan checks each resource an operation sets against the agent's reach **at that point in
  this order**: a create against its creation unit's chain; an update against its placements after the plan's
  additions and before its removals. And it checks every resource the agent ends with against its **final** reach,
  since later uses refuse `ResourceOutsideUnit`. A miss is `blueprint.unknown_reference` with "outside this agent's
  reach".

### r2.6 Digest and view (S1.2, S1.4)
- Digested: `{format_version, document_digest, target, operations}` where each operation includes its `authority`
  (the `ManagementTarget`, a fact of the plan) and **excludes** `permitted` (the viewer's mark) and the `skipped`
  list (r2.4). Two viewers of the same plan get the same digest.
- A refusal may state an entity's kind, slug and the unit it belongs to — company addresses and the tree — and never a
  field value of an entity outside the viewer's managed set.

### r2.7 MCP versions and the spam interlock (S1.3, S1.5)
- An `mcp` grant resolves to the operation's currently reviewed version (01A.5). An agent bound to an older version
  re-plans to an `UpdateAgent` re-pointing it. `blueprint_plan_roundtrip_` builds its states on current versions, and
  `blueprint_plan_` has the older-version case.
- A public desk or an `open_to_public` agent hits the owner's spam interlock (`confirm_spam_disabled`). Plan does not
  report it; p03 decides (recorded as a p03 question in HANDOFF).

### r2.8 Verification additions (replaces nothing; adds to D1.11)
- `blueprint_plan_`:
  - target with more named units than `MAX_UNITS` live (pure inputs with 40 units, a one-unit document): correct
    plan;
  - stated `members` against 300 live members: every removal;
  - a live list over its product bound: `blueprint.too_large`;
  - an operation count over `MAX_PLAN_OPERATIONS`: `blueprint.too_large`;
  - lead change as one `AssignRole` with `replaces`;
  - decider change with informed sponsors present (assign new decider, then removals; no successor needed);
  - set emptied with the decider last;
  - holders without a decider: refused;
  - archived unit with fields and `archived: true`: empty, listed in `skipped`;
  - restore of a nested unit with its parent: two restores, parent first;
  - restore of a child under an unrestored parent: refused;
  - `model: default` equal, update to the resolved pair, and no default;
  - an older MCP version: `UpdateAgent`;
  - a resource reached only after a member addition: accepted;
  - a resource only the removed placement reached: refused.
- `blueprint_plan_digest_`: `permitted` and `skipped` do not change the digest; `authority` does.
- `blueprint_plan_roundtrip_`: includes a goal with a decider and informed sponsors, and agents on current MCP
  versions.
- `blueprint_plan_references_` (database):
  - a model whose connection a sibling unit owns: `unknown_reference`;
  - an agent reaching a unit only through a role holding: accepted;
  - a 501-member unit: `blueprint.too_large` from the real read;
  - a company with more than 33 units and a one-unit document: plans.

## Gate 10B-P02-D1 r3 — changes from r2 (2026-11-28)

Answers `10B-P02-D1-R2-F1` and `R2-F2`; r2 text not named here stands.

### r3.1 Read a list only when it is stated (R2-F1; replaces r2.1 "each named unit that exists: … all its members,
all its role holders" and the bound paragraph)
- A named unit's row, chain, budgets and own desk are always read. Its members, reviewers and sponsors are read only
  when the document states that list (sponsors: when `decider` or `informed` is stated, r3.2), and its lead when
  `lead` is stated. A root's `members` cannot be stated (D1.3), so a root's members are never read. Whether an
  agent written under a unit is already its member (02B.5) comes from that agent's placements, which are always read.
- A stated list is read in full up to the plan's list bound `MAX_PLAN_LIST_ROWS` = 2,000 rows, one past it read to
  detect the excess, which refuses the plan with `blueprint.too_large` naming the entity and list. This is the plan's
  own bound, not `MAX_DEPARTMENT_ROSTER_ENTRIES` (a display cut). Room rosters keep `MAX_ROOM_MEMBERS` (an owner
  cap); an agent's placements and bindings keep 1,000. An unstated list is never read and never refuses a plan.
- r2.8 additions: `blueprint_plan_`: a unit with 2,500 live members and `members` unstated plans; with `members`
  stated, `blueprint.too_large`. `blueprint_plan_references_` (database): a root with more than 500 people plans
  a root-level document in place.

### r3.2 Partly stated sponsors (R2-F2; extends r2.3)
- The effective set is per field: `decider` = the stated value, else the live decider; `informed` = the stated
  list, else the live informed sponsors. r2.3's refusals apply to the effective set: holders without a decider, and
  the decider also listed in `informed`, are `blueprint.invalid` at the path of the stated field.
- A replaced decider is no longer a sponsor unless the effective `informed` lists it. A stated `decider` with
  `informed` unstated therefore drops the old decider: `AssignRole {decider: true}` of the new one, then
  `ClearRole` of the old one, now demoted. This matches the lead, where a replacement leaves no trace, and p01's
  export, which states `decider` alone when there are no informed sponsors.
- The four cases:

  | Stated | Live | Result |
  | --- | --- | --- |
  | `decider: C`, `informed` unstated | decider `D`, informed `I…` | assign `C` decider, clear `D`; `I…` kept |
  | `decider: ""`, `informed` unstated | informed `I…` (non-empty) | `blueprint.invalid` (holders without a decider) |
  | `informed` contains `D`, `decider` unstated | decider `D` | `blueprint.invalid` (decider also informed; state a new decider) |
  | `informed: [X]`, `decider` unstated | no decider | `blueprint.invalid` (holders without a decider); `informed: []` is no operation |

  All four go into `blueprint_plan_`.

## Gate result and implementation refinements

- `10B-P02-D1` r3 **PASS** by B (round `10B-P02-D1-R3`, digest `d1496ddc…20153d3`, TASK `e3f2c655…7bf2869`).
- Refinement 1 (takes `10B-P02-D1-R3-S1`; reviewed in the batch review): with `informed` unstated, the effective
  `informed` is the live informed sponsors **minus the effective decider**. So `decider: C` where `C` is live informed
  promotes `C` (`AssignRole {decider: true}`, owner's `decider = EXCLUDED.decider OR …`). A *stated* `informed` that
  lists the decider stays `blueprint.invalid`. Case added to `blueprint_plan_`.
- Refinement 2 (found while implementing; for batch review): a principal a read list names that has
  **no address** is never removed by a stated list (members, reviewers, sponsors, room roster). No
  document can name it, and p01's export already omits it as `UnaddressedMember`, so without this
  an unedited export would re-plan to removals. Pinned by `blueprint_plan_a_stated_list_replaces…`
  and the round trips.
- Refinement 3: a refusal path names a list entry by its **slug** (`unit.units[lab].agents[helper]`).
  p01's `parse` sorts entity and set lists after validating, so an index would point at a different
  entry than the one the author wrote. Ordered lists (an agent's tools and skills) keep their index.
- Refinement 4: every reference of an agent (model, tools, skills) and every stated sponsor name is
  resolved before a refusal stops that entity (02C.2, "every missing name").
- Refinement 5: an archived target `T` that the document does not restore is `unit.archived` at
  `unit` (r2.4's last sentence); a restored `T` may restore its children under it.
- Refinement 6 (p01 port change): `BindingRecord::Mcp` gains `connection_id`, `reviewed_version`
  and `remote_name`; `Http`/`Workflow` gain the binding id. Plan compares tools as `ResolvedTool`,
  so a re-reviewed version or a re-pointed alias changes the digest. Export ignores the new fields.
  `PlanAgent.skills` carries each assigned skill's id and owning unit.
- Refinement 7: an `existing` alias whose MCP binding's connection is deleted or disabled is
  `blueprint.unknown_reference` (carried from p01 acceptance). Unstated live tools and skills are
  checked against the final reach only when the plan removes one of the agent's placements, so an
  unrelated document is never refused for a state the plan does not change.

## B1 implementation (02A–02D)

Files (new unless marked):
- `src/application/blueprint/operation.rs`: `Operation`, refs, `Step {operation, authority}`, change
  structs, `ResolvedTool`, `ChangePlan`, `Skipped`, `Refusal(s)`, `RefusalCode`, `Origin`,
  `MAX_REFUSALS` 64, `MAX_PLAN_OPERATIONS` 4,096.
- `src/application/blueprint/plan/`:
  - `mod.rs`: `names`, `plan`, `permitted`, `Index`, `Planner`, phases;
  - `units.rs`: root placement, unit fields, archive and restore, budgets, members;
  - `roles.rs`: lead, reviewers, sponsors;
  - `channels.rs`: skills, the own desk, desks, rooms;
  - `agents.rs`: model, tools, skills, reach.
- `src/application/blueprint/preview.rs`: the response view, with `permitted` marks and 64 KiB text
  bounding.
- `src/application/blueprint/mod.rs` (mod): the `preview` use case.
- `src/application/blueprint/canonical.rs` (mod): `digest_of`.
- `src/application/blueprint/export.rs` (mod): `desk` and `default_alias` are now `pub(super)`;
  patterns cover the new binding fields.
- `src/application/ports/blueprint.rs` (mod): `plan_inputs`, `PlanNames`, `PlanInputs` and their
  records, `MAX_PLAN_LIST_ROWS` 2,000, `MAX_PLAN_AGENT_ROWS` 1,000.
- `src/adapters/persistence/blueprint_plan.rs`: the plan read.
- `src/adapters/persistence/blueprint.rs` (mod):
  - reads parameterized by bound and scope (`AgentScope`, `SkillScope`, `ChannelScope`) and shared
    with the plan read;
  - `agent_record` and `referenced` extracted.
- `src/adapters/http/routes/department.rs` (mod): `POST …/blueprint/plan` with `DefaultBodyLimit`
  at `MAX_DOCUMENT_BYTES`, and `sends_yaml`.
- `src/adapters/persistence/mod.rs` (mod): module registration.

Tests:
- `src/application/blueprint/plan_tests.rs`: 28 pure tests.
- `src/adapters/persistence/blueprint_plan_tests.rs`: 3 database tests, nested in
  `department_tests.rs` as `mod blueprint_plan`.
- The route test appended to `blueprint_route_tests.rs`.
- `export_tests.rs` helpers made `pub(super)`.

No SQL macro was added. Every query is a runtime `sqlx::query*` call, so `.sqlx/` is unaffected,
and `cargo sqlx prepare` is left to the final gate. No migration was added.

### Verification mapping (criterion → test → decisive assertion)

- **02A.2 root placement:** `blueprint_plan_places_the_root_at_the_target_a_child_or_a_new_child`.
  Asserts an update of `T`, an update of the child, a create under `T`, and a conflict for a unit
  elsewhere and for a person's address.
- **02A.3–5 identity, outside, move:** `blueprint_plan_refuses_outside_target_moves_and_kind_conflicts`.
  Asserts an agent and a skill outside the target as `outside_target`, a skill and a unit inside it
  but elsewhere as `move_unsupported`, and a desk at a person's address as `conflict`.
- **D1.3 root restrictions:** `blueprint_plan_root_restrictions`, covering members, desk and archive
  on the root.
- **02B.1 create, update, no-op:**
  - `…creates_a_new_child_with_its_contents_in_order` covers the phase order and authority;
  - `…create_with_an_existing_lead…`;
  - `…updates_stated_fields_only_and_an_equal_document_is_empty`, including clearing with `''`;
  - `…no_operation_removes_an_unnamed_entity`.
- **02B.2 stated lists replace, unstated untouched:**
  - `…a_stated_list_replaces_and_an_unstated_one_is_untouched` (members, budgets, the ghost kept);
  - `…three_hundred_live_members…` (every removal);
  - `…a_written_agent_joins_its_unit…` (02B.5, membership from placements when unstated).
- **02B.4, r2.4 archive and restore:**
  - `…archive_is_last_and_a_re_plan_of_an_archived_unit_is_empty`, with `skipped`;
  - `…restores_parents_first_and_refuses_a_child_under_an_archived_parent`, which also covers an
    archived target refused or restored, and a new unit under an archived target.
- **r2.3, r3.2 and refinement 1, roles:**
  - `…a_lead_change_is_one_assignment_that_replaces` (with `replaces`, and the clear);
  - `…a_decider_change_assigns_first_and_removes_the_decider_last`: new decider with informed
    present, set emptied, promotion, r3.2 row 1, unchanged decider;
  - `…refuses_sponsor_sets_the_owner_cannot_reach`: r3.2 rows 2–4 and holders without a decider.
- **r2.2 models:**
  - `…default_model_is_equal_updated_or_refused` (equal, unset, update to the resolved pair, no
    default);
  - `…a_model_outside_the_agents_reach_is_refused`.
- **r2.7 MCP version:** `…an_older_mcp_version_re_plans_to_the_current_one`. Covers the update to
  the current version, `existing` kept, and a deleted connection refused.
- **r2.5 reach:**
  - `…reach_follows_the_placements_the_plan_adds_and_removes`: reached after an addition, not
    reached otherwise, and the removed placement's skill refused;
  - `…a_role_holding_counts_as_a_placement_for_reach` (S1.1).
- **02C.2 every missing name:** `…every_unknown_reference_is_reported_together`, six together.
- **02C.4 refusal bound:** `…collects_at_most_sixty_four_refusals`.
- **r2.1 operation bound:** `…refuses_more_operations_than_the_plan_bound`.
- **02B.7 digest:**
  - `blueprint_plan_digest_follows_touched_rows_and_the_document_only`: equal inputs equal; changed
    by a touched field, a re-pointed skill row, or a changed document; unchanged by an untouched
    unit;
  - `…digest_excludes_the_viewer_mark_and_skipped_units`: `skipped` outside, `permitted` per viewer,
    `authority` serialized with the operation.
- **Round trip, pure:**
  - `blueprint_plan_roundtrip_of_an_export_is_empty_at_the_unit_and_at_its_parent`, over the p01
    export fixture with workflow, HTTP, MCP and built-in tools, an ancestor skill, a ghost member
    and a ghost on the room roster;
  - `…roundtrip_of_a_goal_with_a_decider_and_informed_sponsors_is_empty`.
- **Read key:** `blueprint_plan_names_list_what_the_document_uses_and_which_lists_it_states`.
- **Database round trip and references:**
  - `blueprint_plan_references_an_export_plans_back_to_nothing_through_the_database`: the real
    `launch` fixture exported in JSON and YAML plans to no operations at the unit and at its parent;
    a soft-deleted connection is refused;
  - `…reports_every_missing_name_and_resolves_by_reach`: seven refusals together; an ancestor's
    skill resolves; a sibling's skill and model do not;
  - `…refuses_an_archived_target_and_reads_only_stated_lists`:
    - more than 33 units;
    - 2,001 members unstated plans and stated is `blueprint.too_large`;
    - a root with more than 2,001 people plans in place;
    - an archived target is refused, and its restore plans.
- **02D route:** `blueprint_plan_authorization_marks_what_the_viewer_cannot_do_and_hides_the_unit`.
  - A lead's YAML preview shows `assign_role` as not permitted and `update_unit` as permitted.
  - The owner's preview is all permitted, with the same digest.
  - A JSON default body is accepted.
  - An over-bound body is `blueprint.too_large`.
  - `404` for a sibling lead, a member, a stranger, another company, and the lead at the sibling unit.
- **Not exercised:**
  - An agent actor: the route takes `AuthenticatedUser`, people only. Agent origin is p05.
  - The axum `DefaultBodyLimit` layer itself: the handler is called directly; the parse bound is
    what the test hits.
  - The reviewer and sponsor bound over 2,000, through the database.
  - A room roster over 64 (the owner caps it).
  - `MAX_PLAN_AGENT_ROWS`.

### B1 checks (2026-11-29)

Environment: `DATABASE_URL=postgres://mac02@localhost:5432/openbot_p09p01_mac02`, so tests run on
`…_test`. `CARGO_TARGET_DIR=…/scratchpad/target-b3`, toolchain 1.95.0.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Blueprint tests | `cargo +1.95.0 test --locked --offline --lib -- blueprint_` | 59 passed: 27 p01, 28 plan, 3 database, 1 route | `logs/b1-blueprint-tests.txt` |
| Stack budget | `PATH=…1.95.0…/bin:$PATH bash scripts/stack-budget.sh --offline -- blueprint_` | exit 0; 59 passed at 2 MiB | `logs/b1-stack-budget.txt` |
| Format | `cargo +1.95.0 fmt --check` | exit 0 | `logs/b1-fmt.txt` |
| Clippy | `cargo +1.95.0 clippy --locked --offline --lib --tests` | exit 0; 10 warnings, all in untouched files (the `964626c3` baseline) | `logs/b1-clippy.txt` |

## B1-R1 corrections (2026-11-29)

| Finding | Disposition | Change | Test (decisive assertion) |
| --- | --- | --- | --- |
| F1 (medium) own-desk address | Fixed | `channels.rs::desk` takes the unit's live `own_desk` and refuses a `desks` entry that is it (`blueprint.conflict`, "state it under `desk`"). `mod.rs::stated_addresses` collects every address the document states (agents, desks, rooms, aliases; parse has made them unique). `units.rs::new_unit` refuses a new unit without `desk` when its slug, the address its own desk takes, is among them. With `desk` stated, parse already claims that desk's address. | `blueprint_plan_refuses_a_desk_room_or_agent_at_a_units_own_desk_address`: `unit.desks[team].slug` conflict; a room and an agent at a new unit's slug both give `unit.units[crew].slug` conflict; `desk: {slug: crew-desk}` frees it (plans) |
| F2 (low) final reach of kept/unstated resources | Fixed | `BindingRecord::Http` carries `connection_unit` (the HTTP connection's `unit_id` when enabled, `None` when disabled; read by a LEFT JOIN on `workflow_http_connections` in `blueprint.rs::bindings`). `Planner::connection_unit` gives the owner of a live MCP or HTTP tool. `kept_tool` refuses a disabled HTTP connection and checks reach for both. `unstated_resources` checks HTTP tools and, when `model` is unstated, the live model's ready connection against the end reach. A workflow tool has no unit: the owner checks its registration company-wide (`agent_authoring/choices.rs`), so there is nothing to reach. A live model with no ready connection is not checked; the owner resolves models only on create. | `blueprint_plan_a_removed_placement_checks_the_unstated_model_and_http_tools`: removing the sibling placement refuses `…agents[helper].model` and `…agents[helper].tools`; kept by name, `tools[0]` (HTTP) is refused, the workflow tool is not; without the removal the plan is empty; with the connection disabled, `tools[0]` is refused. Database: `blueprint_plan_references_an_export_plans_back_to_nothing_through_the_database` still round-trips (the join returns the unit) and, after `enabled = false`, gives exactly one HTTP `unknown_reference` under `unit.agents[helper].tools[` |
| F3 (low) cut named lists | Fixed | `blueprint_plan.rs::within` refuses `blueprint.too_large` when a named agent, skill or channel list is read one past `MAX_PLAN_LIST_ROWS`. Bound list: named agents, named skills, named desks and rooms, each at most 2,000. Named agents can exceed it, because members, reviewers and rosters may name more than 2,000 existing agents (B1-R2 remark), so the guard is reachable. | `blueprint_plan_bound_refuses_a_named_list_read_past_it`: 2,000 pass, 2,001 is `blueprint.too_large` |
| F4 (low) defaulted alias duplicates | Fixed | `agents.rs::tools` refuses a resolved tool whose alias another resolved tool already has (`blueprint.invalid` at `tools[i].alias`). | `blueprint_plan_refuses_two_tools_whose_defaulted_aliases_meet`: two unaliased `lookup` operations refuse `unit.agents[helper].tools[1].alias`; aliasing one plans |
| S1 (optional) sponsor swap at the limit | Recorded for p03 | Additions are `Place` and removals `Unplace` by design (gate r2.3, r2.5: placements narrow last, and no removal needs a successor). Reordering would reopen that gate. p03 apply must either refuse up front when live + added sponsors exceed the owner's limit or surface `department.sponsor_limit` as the step's failure. | — |
| S2 (optional) room roster | Recorded for p03 | `CreateRoom` is emitted without a roster, followed by `AddRoomMember` per principal. p03 decides whether apply folds them into one create. | — |

Also for p03: a Kept tool is identified by its binding row id, which must survive a binding rewrite (or apply
must re-resolve by alias).

### B1-R2 checks (2026-11-29)

Same environment as B1.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Blueprint tests | `cargo +1.95.0 test --locked --offline --lib -- blueprint_` | 63 passed: 27 p01, 31 plan, 3 database, 1 route, 1 adapter bound | `logs/b1r2-blueprint-tests.txt` |
| Test list | `… -- blueprint_ --list` | 63; the 59 of B1 plus the 4 new | `logs/b1r2-blueprint-list.txt` |
| Stack budget | `PATH=…1.95.0…/bin:$PATH bash scripts/stack-budget.sh --offline -- blueprint_` | exit 0; 63 passed at 2 MiB | `logs/b1r2-stack-budget.txt` |
| Format | `cargo +1.95.0 fmt --all -- --check` | exit 0 | `logs/b1r2-fmt.txt` |
| Clippy | `cargo +1.95.0 clippy --locked --offline --lib --tests` | exit 0; the 10 baseline warnings, none in blueprint files | `logs/b1r2-clippy.txt` |

Artifact for `10B-P02-B1-R2`: digest `dcbd7a1db891eac4dc4897d05bf0e3c2b96660145d0c4df6e9dd7cf5702192cc`, base `964626c3`,
exclusion `plan/10-blueprints/phases/p02/docs` (`logs/10B-P02-B1-R2-snapshot.txt`); manifest
`logs/10B-P02-B1-R2.evidence.json` validated (5 PASS).
