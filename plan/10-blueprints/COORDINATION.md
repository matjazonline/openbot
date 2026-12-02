# Plan coordination: 10-blueprints

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- Authority: /Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/10-blueprints/COORDINATION.md
- Writer: Claude Code root session in `/Users/mac02/orca/workspaces/openbot/plan08_ph1` (branch `plan08_ph1`),
  workflow implement-opus-reviewed-2_4, started 2026-11-28.
- Revision: 26

## Plan-wide instructions

r1 (2026-11-28): The user authorized starting this plan once plan 09 was complete ("when this plan is complete,
commit and start with next plan"); plan 09 is committed as `964626c3`, the starting commit of this plan. Phases run
sequentially in this worktree, p01 through p07, each starting from the accepted artifact of the one before. User
decisions of 2026-11-28 are recorded in the README: design choices 1–10 adopted; proposals 1, 2, 4 and 5 confirmed;
proposal 3 declined (Agent Builder keeps `create_agent` and `create_desk_for_agent`; p05 removes neither). Plans
07, 08 and 09 are implemented on this branch, so the document type includes their fields from p01 (the README's
"default is to wait" option no longer applies). Nothing in this plan is committed until the user says so.

## Phase directory

| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| p01 | root (this session) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/10-blueprints/phases/p01/docs/TASK.md`, `HANDOFF.md` |
| p02 | root (this session) | same worktree, after p01 accepted at `398eb855…` | `plan/10-blueprints/phases/p02/docs/TASK.md`, `HANDOFF.md` |
| p03 | root (this session) | same worktree, after p02 accepted at `dcbd7a1d…` | `plan/10-blueprints/phases/p03/docs/TASK.md`, `HANDOFF.md` |
| p04 | root (this session) | same worktree, after p03 accepted at `c8d3fadf…` | `plan/10-blueprints/phases/p04/docs/TASK.md`, `HANDOFF.md` |
| p05 | root (this session) | same worktree, after p04 accepted at `71a53c94…` | `plan/10-blueprints/phases/p05/docs/TASK.md`, `HANDOFF.md` |
| p06 | root (this session) | same worktree, after p05 accepted at `e8304fd9…` | `plan/10-blueprints/phases/p06/docs/TASK.md`, `HANDOFF.md` |
| p07 | root (this session) | same worktree, after p06 accepted at `67fbae0b…` | `plan/10-blueprints/phases/p07/docs/TASK.md`, `HANDOFF.md` |

## Cross-phase notices

### 10B-C001 / r2
- State: active
- Origin: p01, gate 10B-P01-D1 r3 (`phases/p01/docs/TASK.md`, sections r2 and r3).
- Targets: p02, p03, p04, p05, p06.
- Contract changes against the plan text:
  1. `default_model` is not a v1 unit field (it is a setting of a credential-bearing model connection the document
     cannot own). 01A.3, the README's 07 row and 03C's mention are superseded; export lists the unit's model
     connections in `omitted`. An agent's `model` is `default` | `{provider, model}`.
  2. A unit's own desk is `unit.desk` (identified by the provisioning record), not "the desk that shares its slug";
     `desks` lists the other desks. 04A.2's wording is superseded. p02 refuses `desk` on a root and a `desks` entry
     at the own desk's address.
  3. Explicit `null` is refused; clearing uses `""`, `escalation: inherit`, `target_date: none`, `model: default`.
  4. Tool grants are `builtin`, `mcp {connection, operation}` and `existing <alias>`; HTTP grants are not in v1.
     Plan resolves every `existing` alias against the target agent's live bindings and refuses the unresolved.
  5. (r2, from p01 B1) `omitted` connection entries are `mcp_connection {unit, connection}`, `http_connection
     {unit, origin}` and `model_connection {unit, provider, default}`; tool omissions are aggregated per agent and kind
     (`http_tool`/`workflow_tool {agent, aliases}`).
  6. (r2) A single role holder (`roles.lead`, `roles.sponsors.decider`) is a principal slug, or `""` stating none.
  7. (r2) Bounds without a product constant: desk/room aliases ≤ 64, allowlist ≤ 512, reviewers ≤ 128; desks + rooms
     ≤ 64 counts own desks. Export refuses a live setup the format cannot hold with `blueprint.too_large`.
  8. (r2) YAML input refuses every explicit tag and YAML's null scalars (empty, `~`, `null`), reported by line.
- Responses: p02 -> acknowledged (TASK Coordination); p03 -> satisfied (p03 TASK Acceptance); p04 -> pending; p05 -> satisfied (p05 TASK "Coordination": documents through the p01 types); p06 -> satisfied (p06 accepted at `67fbae0b…`: docs/blueprints.md field reference checked both ways).

### 10B-C002 / r2
- State: active
- Origin: p02, gate 10B-P02-D1 r3 and review 10B-P02-B1-R1/R2 (`phases/p02/docs/TASK.md`).
- Targets: p03 (and p05, which plans for agents).
- Contract the plan hands apply:
  1. The plan is `ChangePlan {steps, plan_digest, document_digest, skipped}`. Each step is an `Operation` with its
     `authority`; `operation.rs` is the list. Steps run in phase order: Restore, CreateUnit, Skill, CreateAgent,
     Place, UpdateAgent, Unplace, Channel, UnitSettings, Archive. The digest covers format_version,
     document_digest, target, and the steps with their authority; the viewer's `permitted` and `skipped` are not
     covered. Apply re-plans and compares digests.
  2. Refs are `Existing(id)` or `New(slug)` for units, principals and channels; apply binds `New` to the rows it
     creates.
  3. A `Kept` tool is identified by its binding row id; apply must keep that id through a binding rewrite, or
     re-resolve it by alias.
  4. S1: sponsor additions (Place) precede removals (Unplace), so a swap at a unit already at the owner's sponsor
     limit hits `department.sponsor_limit`. Apply refuses that up front or reports it as the step's failure.
  5. S2: `CreateRoom` carries no roster; `AddRoomMember` steps follow. Apply may fold them into one create.
  6. r2.7: whether plan or apply reports the MCP spam interlock is p03's to decide.
  7. A kept HTTP tool whose connection is disabled, and a deleted MCP connection, re-plan to
     `blueprint.unknown_reference`.
  8. (r2, from gate 10B-P03-D1 r2.1) Step authority follows the owner:
     - `UpdateUnit` takes the structural authority (the parent's, or `Root`).
     - A role step at the root takes `Authority::Owner`.
     - `permitted` takes `Viewer {managed, owner}`.
     Plan digests change. p03 makes the edit in the p02 planner and its batch review covers it.
- Responses: p03 -> satisfied item by item (p03 TASK Acceptance); p05 -> satisfied (p05 TASK "Coordination"; B1–B3 accepted, B3 at `735ed572…`).

### 10B-C003 / r1
- State: active
- Origin: p03, accepted at `c8d3fadf…` (`phases/p03/docs/TASK.md`, "B1-R1 corrections" and "Acceptance").
- Targets: p05 (the agent origin and the refusal receipt), and any later caller of apply.
- The contract apply hands its callers:
  1. `blueprint_apply::apply_on(tx, templates, command, locked_at)` runs on a transaction that the caller opened
     with `department::begin_department_write`. `locked_at` is the instant that prefix was taken, and
     `APPLY_DEADLINE` (10 s) counts from it. `apply_on` commits nothing. It returns
     `Ok(Ok(Application))`, `Ok(Err(ApplyRefusal))` with its savepoint rolled back (so a receipt may be written on
     the same transaction), or `Err` for a database failure.
  2. Busy is the product's existing 409. It comes from `company_level_authority::database` at the prefix or inside
     a step, and is recognised by `is_busy`. It is never an `ApplyRefusal`.
  3. Each owner rechecks the actor's authority. `WorkflowActor` is a user, so an agent origin needs its own actor
     path (p03 refinement 2). `ApplyCommand` has no origin field yet.
  4. The record's `origin` is `'person'`, and the fingerprint covers `origin: "person"`. p05 adds the agent columns
     the schema's origin CHECK already admits.
- Responses: p05 -> satisfied (p05 TASK "Coordination"; B1–B3 accepted, B3 at `735ed572…`).

### 10B-C004 / r1
- State: active
- Origin: p04, gate 10B-P04-D1 r2 (`phases/p04/docs/TASK.md`).
- Targets: p05 (builder documents) and p06 (UI and docs).
- Contract:
  1. A stated desk `bindings` list, or a binding's `schedules` list, configures the entries it names and leaves
     the others as they are (README design 4 note). Naming responder B where A is live leaves both bindings;
     replacing A needs A stated with `active: false`.
  2. Binding `resources` and `escalation` are not in v1 (`omitted`: `binding_resources`, `binding_escalation`).
  3. New codes: `blueprint.ambiguous_binding`, `blueprint.role_unfilled`, `blueprint.binding_resources`,
     `blueprint.procedure_draft`, `blueprint.procedure_source`.
  4. `Authority` gains `RunAs(principal)`, `All(..)` and `Definition(id)`; `Viewer` carries the viewer's person
     principal.
- Responses: p05 -> satisfied (p05 TASK "Coordination"; B1–B3 accepted, B3 at `735ed572…`); p06 -> satisfied (docs/blueprints.md lists and codes; accepted at `67fbae0b…`).

### 10B-C005 / r1
- State: active
- Origin: p04 B2 review (`10B-P04-B2-F1`, `10B-P04-B2-F2`; `phases/p04/docs/TASK.md` "B2-R1 corrections").
- Targets: p05 (builder documents), p06 (UI and docs), p07 (verification).
- Contract (what a carried procedure can be, README decision 8 note):
  1. An entry equal to its live publication plans nothing and is not compiled, so a unit's export re-plans to
     nothing in its own company whatever its procedures use.
  2. A carried source may run an agent the same document creates: plan assumes it, and apply creates it,
     publishes its first revision (as a responder's agent is published) and compiles against it.
  3. A new or changed carried source is compiled without HTTP or MCP operation selections and with the
     deployment's refused step kinds (memory steps), and its child procedures are pinned by version id, which
     exists in one company only. Such a source is refused `blueprint.invalid` at `unit.procedures[id].source`
     with the compiler's diagnostic; it is made in the editor and bound by id.
- Responses: p05 -> satisfied (p05 TASK "Coordination"; B1–B3 accepted, B3 at `735ed572…`); p06 -> satisfied (docs/blueprints.md carried workflows; accepted at `67fbae0b…`); p07 -> satisfied (journey 3 carries a procedure across companies; the full suite reruns the carried cases; accepted at `3a2f2ada…`).

### 10B-C006 / r5
- State: active
- Origin: p05 gate review (`10B-P05-D1-R2-F2`), user decision 2026-11-29 (`phases/p05/docs/TASK.md`, gates r3–r7).
- Targets: p03's accepted apply (changed by p05), p06 (docs), p07 (final gate).
- Contract:
  1. Every lease operation and the apply's `lock_team` take the company row `FOR NO KEY UPDATE`; lease renewal is
     bounded at 2 s and a failed renewal stops the step. An apply therefore holds the row well under 2 s.
  2. `APPLY_DEADLINE` is 1.5 s (was 10 s); the operation cap is replaced by the cost budget of item 7. A larger
     setup is applied in parts, unit by unit; the deadline refusal and the budget's refusal say so.
  3. A competing test keeps the bounds coupled: a step renewing during an apply held to its hard end survives.
  4. (r2) Hard end `locked_at + 1.75 s` (step deadline 1.5 s inside); every lock/statement timeout inside an apply is
     capped at the hard end. `MAX_PLAN_OPERATIONS` is set in p05 B1 from a measurement (expected 128–256) and
     recorded here; the 512 of r1 is provisional.
  5. (r2) The renewal margin covers one apply, not a renewal queued behind several waiting company writers.
  6. (r2) A deadline refusal of an approved agent apply spends the approval; the Builder proposes again in parts.
  7. (r3) The cap is a cost budget, `MAX_PLAN_COST` = 384 units of ≈ 2 ms (release). Weights: 20 for a kind that
     compiles or publishes, 3 for a row-set create, 1 otherwise. One apply ≈ 8 new agents with desk and responder,
     or ≈ 384 member changes. Item 2's operation cap is superseded.
  8. (r4) Test builds (`cfg(test)` only) run with `HoldLimits::SUITE` (30 s); the production bound is guarded by
     serial hold tests at `HoldLimits::PRODUCTION` and a serial debug per-kind cost gate in CI. Calibration lowers
     the budget, never raises the hold.
  9. (r4) User decision 2026-11-30: about 8 new agents per apply is accepted; compile-before-lock is a follow-up
     outside this plan (README decision 9).
  10. (r5, gate r7) The pair is lowered to `APPLY_DEADLINE` 1.25 s and hard end 1.5 s (supersedes items 2 and 4's
      figures), so the stop after the end and a queued renewal's own work (up to 310 ms in `lease-budget.sh`'s
      record) fit the 2 s bound. Per-statement timeouts count from each statement's start, so the end is enforced
      by the apply itself: at the end its work is dropped wherever it is (statement or compile), the statement it
      left running is cancelled with `pg_cancel_backend` from a second pool connection, and the connection is
      settled before the savepoint rolls back (`blueprint_apply/hold.rs`). The budget is unchanged at 384.
  11. (r5, gate r7) Weights: 12 for an own desk, an archive or a restore; an archive adds 3 per descendant unit,
      channel and placed principal of its subtree, which the plan read counts. A unit too large to archive in one
      apply is refused `blueprint.too_large` and archived from its own archive action. That action, like every
      other company-row holder outside the blueprint apply, is not bounded by this notice.
  12. (r5) For p06's deployment notes: the cancel needs a direct (or session-pooled) connection and a role that may
      signal its own backends; `blueprint.hold_cancel_unavailable` is logged when it cannot be sent. For p07: count
      that warning in the final gate, and re-measure the release figures alone.
  13. (r5) The serial gate is `scripts/blueprint-hold-budget.sh` (CI step "Blueprint hold budget", `check.sh` gate):
      the hold tests at production limits and the per-kind debug cost budgets.
- Responses: p05 -> satisfied (implemented in B1, accepted at `14c266e0…`); p06 -> satisfied (item 12: docs/blueprints.md and docs/deploy.md deployment notes; accepted at `67fbae0b…`); p07 -> satisfied (serial gate passes alone; the cancel warning is not countable in tests, the production-limit hold tests show each cancel sent; release figures re-measured alone: every kind under the 1.25 s deadline, Removals 0.94–1.00 s at the full budget, about 2.5 ms a unit against p05's 2.0, no weight or bound changed; p07 TASK "B2 progress"; accepted at `3a2f2ada…`).

### 10B-C007 / r7
- State: active
- Origin: p05 B2 (`phases/p05/docs/TASK.md` "B2 implementation", gate `10B-P05-D1` D1.1–D1.8 at r7).
- Targets: p06 (the Builder's docs and prompt context, the decision page copy), p07 (final gate).
- Contract:
  1. The blueprint tools are `read_unit_blueprint(unit)`, `plan_blueprint(target, document)` and
     `apply_blueprint(target, document, plan_digest)`. The Builder keeps `list_company_agents`, `create_agent` and
     `create_desk_for_agent` (proposal 3 declined), so it holds six tools, not four (p06 spec item 4 says four).
  2. Reach: the requester must manage the named unit (`workflow.provisioning_forbidden`), and the unit must be the
     run's own unit or below it (`blueprint.outside_run_unit`). A run with no unit of its own may do neither.
  3. Bounds: a document argument is a JSON object under 64 KiB (arguments are frozen at 65,536 bytes); a larger
     setup is proposed in parts. `read_unit_blueprint` answers within 63 KiB or returns `too_large` naming the
     child units to read one at a time; `plan_blueprint` long texts come back as `{bytes: n}`, with `truncated`.
  4. Apply: checked before anyone is asked (refusals, format errors, or a digest that moved → `blueprint.refused`,
     a format code, or `blueprint.stale` with the current digest; nothing parks). Then it parks for the step's
     reviewers; any current member person among them may approve. It applies as the approver, so the approver's
     own authority bounds it (`blueprint.approver_not_permitted` when they do not manage the target,
     `blueprint.no_approver` when no approving person is recorded). No reviewer resolvable →
     `provisioning.approval_unavailable`.
  5. A rejection returns `provisioning.approval_rejected` with the reviewer's `feedback` as the call's result; the
     Builder revises and proposes again (a new call, a new approval). An expiry ends the step
     (`provisioning.approval_expired`). A deadline refusal spends the approval (10B-C006 item 6).
  6. The application row records origin `agent`, the run, the invocation, the proposing agent and its name; the
     command key is `agent:{invocation}`, so a replay returns the saved receipt.
  7. (B2-R1-S1) Other apply receipts: `blueprint.too_large` when the apply ran past its time bound (nothing kept,
     the approval spent; its message says so), `blueprint.operation_refused` when an operation's owner refused under
     the approver's authority, `blueprint.key_conflict`. An approved call whose transaction only waited for its
     locks past the step deadline is retried, not refused, and keeps its approval (B2-R1-F2).
  8. (B2-R1-S1) `read_unit_blueprint` and `plan_blueprint` read on the action transaction at READ COMMITTED,
     under the company row; the product's export reads in one REPEATABLE READ snapshot.
  9. (B2-R1-S1) An agent whose `apply_blueprint` binding was frozen without approval is refused as revoked before
     dispatch; the registration always requires approval for it.
  10. (B3, gate D1.7 r9) Who approves. An agent created holding `apply_blueprint` gets an own workflow whose
      `draft` step parks protected calls for the binding parameter `approvers`: a list of person principals
      (at least one, at most `MAX_REVIEWER_SELECTORS`), required, defaulting to the person who copies the Builder in
      (from the library, or at onboarding). Whoever manages the
      agent's binding edits the list through the binding configuration, which validates it against the schema.
      Every listed person must be a current company member when the call parks: **one who is not disables the
      whole list**, and the call answers `provisioning.approval_unavailable` (its message names this cause), while
      the run still reads, plans and replies. Membership is checked at park, not when the list is configured.
  11. (B3) Fixed at creation. A desk staffed by the Builder answers `provisioning.approval_unavailable`. The
      `create_agent` tool cannot grant `apply_blueprint`, and neither can a blueprint: the product's agent save keeps or removes a
      provisioning built-in but never adds one, so a document stating `apply_blueprint` on a new agent refuses the
      whole apply (`blueprint.operation_refused` on `create_agent`). Copying the Builder from the library is the
      only way to an approving agent; each copy is its own approving agent. (B3-R2-F1 corrects r9 item 2 and
      the earlier wording of this item.)
  12. (B3) An unplaced copy (a library copy with no unit, or one made at onboarding) has no unit of its own: its
      blueprint tools answer `blueprint.outside_run_unit` until it is placed in a unit.
  13. (B3, 05C.3) The decision page plans the frozen document for the viewing reviewer as the apply would (origin
      `Agent`): operations grouped by unit, tool grants, budgets, the agents an archive affects and run-as
      identities called out, the operations the viewer could not perform (shown by kind only, with none of the
      unit's live state, B3-R1-F1), and staleness. It is computed only for an open protected action whose payload
      the viewer may read. Approve is disabled when
      the plan is stale, refused, cannot be computed, does not fit the page bound, or holds an operation the viewer
      could not perform. The apply remains the check.
  14. (B3-R3-S1, p06) A unit holding a Builder copy exports with the blueprint tools on that agent: the document
      re-applies where the grant is kept, but not as a new agent elsewhere. p06's docs say so; removing the three
      blueprint tools from the document makes it portable.
  15. (B3-R3-S1, p07) Plan and preview accept a document that grants a provisioning built-in to a new agent;
      apply refuses it at `create_agent`. A person-origin plan refusal would close the gap; p07 decides.
  16. (r7, p07 decision on item 15) Plan refuses a person's grant of a provisioning built-in the agent does not
      hold (`blueprint.provisioning_grant`, path `operations[i]`), as it does an agent's; the preview, the JSON plan
      route and apply now agree. Keeping a held one plans nothing. `agent_rules::check_person`.
- Responses: p06 -> satisfied (items 1–14 in docs/blueprints.md and docs/agent-builder-context.md, the decision page; accepted at `67fbae0b…`); p07 -> satisfied (item 15/16: a person's plan refuses a new provisioning grant, compared by alias and tool; final gate run; accepted at `3a2f2ada…`).

## Log

r1 (2026-11-28): coordination established; p01 (document and export) registered on `964626c3`. No notices.
r2 (2026-11-28): notice 10B-C001 r1 (format contract changes from gate 10B-P01-D1 r3) targets p02–p06.
r3 (2026-11-28): notice 10B-C001 r2 adds the format refinements p01 B1 made (items 5–8), at reviewer B's request
(10B-P01-B1-R1-S1).
r4 (2026-11-28): p01 accepted in phase at `398eb855…`; p02 registered; p02 acknowledges 10B-C001 r2.
r5 (2026-11-29): p02 accepted in phase at `dcbd7a1d…`; p03 registered; notice 10B-C002 r1 (plan contract for apply)
targets p03 and p05.
r6 (2026-11-29): notice 10B-C002 r2 adds item 8 (step authority follows the owner; p03 amends the p02 planner).
r7 (2026-11-29): p03 accepted in phase at `c8d3fadf…`; 10B-C001 and 10B-C002 satisfied by p03; notice 10B-C003 r1 (apply's caller contract) targets p05; p04 registered.
r8 (2026-11-29): notice 10B-C004 r1 (binding and schedule list semantics, v1 exclusions, new codes) targets p05 and p06.
r9 (2026-11-29): notice 10B-C005 r1 (what a carried procedure can be) targets p05, p06 and p07.
r10 (2026-11-29): p04 accepted in phase at `71a53c94…` (B1 `10B-P04-B1-R4`, B2 `10B-P04-B2-R2`); p05 registered.
r11 (2026-11-29): notice 10B-C006 r1 (apply deadline 1.5 s and plan cap 512, user decision) targets p03's apply, p06 and p07.
r12 (2026-11-29): notice 10B-C006 r2 (hard end, timeouts capped, cap from a measurement, queued writers, spent approval).
r13 (2026-11-29): notice 10B-C006 r3 (cost budget from the measurement; test-build hold limits).
r14 (2026-11-30): notice 10B-C006 r4 (user accepts the measured limit; suite limits test-only; debug cost gate).
r15 (2026-11-30): notice 10B-C006 r5 (hold 1.25 s / 1.5 s ended by the apply with a cancel; archive and restore weights; deployment notes for p06; serial gate script).
r16 (2026-11-30): header revision corrected (r15 was logged but not set); notice 10B-C007 r1 (the Builder's blueprint tool contract from p05 B2) targets p06 and p07.
r17 (2026-11-30): notice 10B-C007 r2 (items 7–9 after `10B-P05-B2-R1-S1`: other apply receipts, the retry after a lock wait, read isolation, a lowered binding).
r18 (2026-12-01): notice 10B-C007 r3 (items 10–13 from p05 B3: the `approvers` setting, what is fixed at creation, an unplaced copy, the decision page).
r19 (2026-12-01): notice 10B-C007 r4 (item 13: a not-permitted operation shows its kind only; the page review is gated to readable open protected actions; after `10B-P05-B3-R1`).
r20 (2026-12-01): notice 10B-C007 r5 (items 10–11: a blueprint cannot create an approving agent; only a library copy can; after `10B-P05-B3-R2`).
r21 (2026-12-01): p05 B3 accepted in phase at `735ed572…`; notice 10B-C007 r6 (item 11 shortened; items 14–15 carry `10B-P05-B3-R3-S1` to p06 and p07).
r22 (2026-12-01): p05 responses to 10B-C001–C006 set to satisfied (5 notices, C001–C005; C006 marked implemented).
r23 (2026-12-01): p05 accepted in phase at `e8304fd9…` (B1 `10B-P05-B1-R2`, B2 `10B-P05-B2-R2`, B3 `10B-P05-B3-R3`, combined `10B-P05-PH-R1`); p06 registered.
r24 (2026-12-01): p06 accepted in phase at `67fbae0b…` (B1 `10B-P06-B1-R2`, B2 `10B-P06-B2-R2`, phase `10B-P06-PH-R1`); p06 responses to C001, C004–C007 set to satisfied; README decision 10 (reduced sample) and follow-ups recorded; p07 registered.
r25 (2026-12-01): notice 10B-C007 r7 (item 16: p07 decides item 15 — a person's plan refuses a new provisioning grant).
r26 (2026-12-02): p07 accepted in phase at `3a2f2ada…` (B1 `10B-P07-B1-R2`, B2 `10B-P07-B2-R2`); p07 responses to C005, C006 and C007 set to satisfied. All seven phases accepted; plan 10 awaits the user's word to commit.
