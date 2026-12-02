# Reviewer findings — 10B-P02

Common context for round `10B-P02-D1-R1`: date 2026-11-28; workflow `implement-opus-reviewed-2_4`; task record
[TASK.md](TASK.md), review record [REVIEW.md](REVIEW.md); batch B1 (02A–02D); stage architecture gate; review-round
note `10B-P02-D1-R1` in [agent-review-notes.md](agent-review-notes.md); reviewer Fable 5.2 (`claude-fable-5-2`),
low reasoning effort as run; phase `10B-P02`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; reviewed
decision revision `10B-P02-D1 r1` (TASK.md sha256 `9afe3f8e…406da3`; snapshot digest
`d1496ddcb7babdd8e303160e981c44776562e3b5a2a815469f951df8d20153d3` on `964626c3`; no p02 code). All defects below
originate in the gated decision.

## 10B-P02-D1-R1-F1 — The live state is the p01 export read, which is cut at the document bounds; a plan over a larger subtree would be computed on a truncated state

- **Classification:** actionable defect, medium to high, architecture / correctness.
- **Evidence:** D1.2: "`state`: `UnitState` of the target (active subtree)"; D1.1: "the target subtree's `UnitState`
  (as p01 reads it)". p01's adapter limits every collection to one past the *document* bound so that export can
  refuse (`src/adapters/persistence/blueprint.rs`: units `LIMIT 33`, agents 65, skills 65, channels 65, members and
  roles 129 per unit). Those are bounds on what one document may hold, not on what a company holds: the product
  allows 500 roster entries per unit (`MAX_DEPARTMENT_ROSTER_ENTRIES`) and has no 32-unit limit. A document is
  meant to be small against a large target (design 4: unnamed entities untouched; README: applied at the root it
  describes the company; the builder targets a goals office that accumulates goals). With the decision as written,
  for a target whose subtree exceeds a bound: (a) a stated `members`, `reviewers` or roster list "replaces" a live
  list of which only the first 129 were read, so removals are silently incomplete and the result does not equal
  the document; (b) units, agents, skills and channels past the cut are absent from `state` while present in the
  name index, with no stated rule for which wins; (c) nothing says the plan is refused instead. D1.1's claim that
  the read "is bounded by the document bound" holds for the name lookups only.
- **Required:** 02B.2 (a stated list replaces the live list, the plan shows each addition and removal), 02B.7
  (operations carry the values they replace), 02A.2 (a shared document becomes a new child of any unit the importer
  chooses).
- **What would close it:** decide the read: the live rows of exactly the entities the document names (units, agents,
  skills, desks, rooms by the name index), with the full live set behind every list the document states, each read
  under a product bound; and a refusal when a live list the document states exceeds what plan will read — never a
  plan over a cut list. Add to D1.11 a pure and a database case: a target with more than `MAX_UNITS` units (and a
  unit with more than 128 members) and a small document, giving the correct plan; a stated list over a longer live
  list giving every removal or the refusal.
- **Instruction lesson:** observation — a read built to refuse at a bound was reused where the bound does not
  apply. Candidate (scope: verification-contracts, contract impact): when a reader is reused, list the limits it
  inherits and say whether each still means what the new caller needs. One instance.
- **Resolution history:** 2026-11-28 open.

## 10B-P02-D1-R1-F2 — Models are resolved company-wide, but the owner checks the agent's reach

- **Classification:** actionable defect, medium, correctness / contract fit with 03.
- **Evidence:** D1.8: "A model must be in a keyed model connection (company-wide, as `ready_models_on`)".
  `resolve_model_on` (`src/adapters/persistence/company_agent.rs:209-262`) checks readiness *and*
  `model_in_reach_on` ("belongs to a department outside this agent's department"); `check_agent_model_reach_on`
  (`src/adapters/persistence/unit_resources.rs:339-370`) refuses `ResourceOutsideUnit` for a model connection
  outside the agent's reach; the tests `unit_model_default_agent_builder_model_follows_the_placement_reach` and
  `unit_model_default_admission_refuses_a_model_moved_out_of_reach` pin it. 02C.1 resolves references "against
  what the target unit may use". As decided, plan accepts `{provider, model}` whose connection a sibling unit owns,
  the preview shows a clean plan (and p05's reviewer approves it), and apply's owner refuses.
- **What would close it:** apply the reach rule of D1.8 to the model's provider connection as to skills and MCP
  connections, with a `blueprint.unknown_reference` for a provider outside the agent's resulting reach, and add the
  case to `blueprint_plan_references_`. Also decide how `model: default` compares with a live agent whose model
  the create path pinned (`resolve_model_on` writes the resolved default into the write), so a re-plan after apply
  is empty.
- **Instruction lesson:** cause unknown; the cited function is one of two checks at the call site.
- **Resolution history:** 2026-11-28 open.

## 10B-P02-D1-R1-F3 — Role operations do not match what the role owner does: a decider change by clear-then-assign is refused, and some stated sponsor sets cannot be reached

- **Classification:** actionable defect, medium, correctness / contract fit with 03.
- **Evidence:** D1.4: "`ClearRole {unit, role, principal}`; a decider change is clear-then-assign within the plan."
  In `src/adapters/persistence/department/roles.rs`: `clear_sponsor_on` (159-211) refuses
  `department.sponsor_needs_decider` when the removed sponsor decides and others remain, unless the removal names
  a `successor` (`DepartmentRoleRemoval.successor`), which `ClearRole` does not carry; `assign_sponsor_on`
  (106-151) demotes the current decider itself when the new one is assigned with `decider: true`, makes the first
  sponsor of a unit the decider whatever the flag says (`assignment.decider || state.holders == 0`), and never
  demotes on a re-assign (`decider = EXCLUDED.decider OR department_roles.decider`). `write_role_on` (213-259)
  replaces the previous lead in the same write. So: (a) the decided sequence fails at apply whenever a goal has an
  informed sponsor; (b) a document stating `informed` with `decider: ""`, or informed sponsors on a unit that ends
  with no decider, cannot be made true, and nothing in D1.3/D1.5 refuses it at plan; (c) whether a lead change is
  one `AssignRole` (the owner's replace) or clear-then-assign (two lead-desk follow passes) is not said.
- **What would close it:** state the role operations as the owner performs them — lead change as one `AssignRole`
  recording the holder it replaces; decider change as `AssignRole {decider: true}` of the new one, the old one
  becoming informed, then `ClearRole` if the document drops them; `ClearRole` of a sponsor carrying the successor
  where one is needed, or ordered so none is — and refuse at plan (`blueprint.invalid`, with the path) a stated
  sponsor set that has holders and no decider. Add both to `blueprint_plan_`, and the round trip of a goal with a
  decider and informed sponsors.
- **Instruction lesson:** observation — the gate cited `assign_department_role_on` for creation and did not read
  the sponsor branch. No instruction change supported.
- **Resolution history:** 2026-11-28 open.

## 10B-P02-D1-R1-F4 — A document that archives a unit cannot be planned a second time

- **Classification:** actionable defect, low, requirements (02B.8).
- **Evidence:** D1.3: "A unit archived live may state only `slug` and `archived: false` …; any other field or
  content is `unit.archived`". A document that states a unit with fields and `archived: true` plans its changes
  and the archive (D1.6, archives last). After apply the unit is archived and the same document is refused, and
  even `{slug, archived: true}` alone is outside what the rule allows. 02B.8: "An empty plan is a valid result: the
  unit already equals the document"; p03's stale path re-plans the same document.
- **What would close it:** allow `archived: true` on an archived unit as no operation, and say what its other
  stated fields mean then (ignored because the unit accepts no configuration, or still refused) so the answer is
  decided, with the case in `blueprint_plan_`.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-11-28 open.

## 10B-P02-D1-R1-S1 — Optional suggestions (not blocking)

- **Classification:** optional.
- **Suggestions:**
  1. D1.8 "placements after the plan": say that role holdings count (`agent_reaches` unions `department_roles`), so
     an agent that only leads a unit reaches it.
  2. D1.7/D1.9: say that `permitted` (viewer-specific) is not in the digested operations, and whether `authority`
     is.
  3. An MCP grant resolves to the currently reviewed version, so an unedited export of an agent bound to an older
     version re-plans to an `UpdateAgent`. That follows 01A.5; say it, and build `blueprint_plan_roundtrip_`
     states with current versions.
  4. Conflict and move refusals name things outside the target subtree to a unit's lead; they are company
     addresses, so I see no leak, but say which facts a refusal may state about an entity the viewer does not
     manage (no field values).
  5. A public desk or `open_to_public` agent meets the spam-scanning interlock (`confirm_spam_disabled`) in its
     owner; decide in p03 whether plan reports it.
- **Resolution history:** 2026-11-28 open, optional.

---

# Round `10B-P02-D1-R2` (recheck of decision revision r2, 2026-11-28)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P02-D1 r2 — changes from r1";
batch B1; stage architecture-gate recheck; note `10B-P02-D1-R2`; reviewer Fable 5.2 (`claude-fable-5-2`), low
reasoning effort as run; phase `10B-P02`; same worktree; decision revision `10B-P02-D1 r2` (TASK.md sha256
`c236f433…fba97c`; snapshot digest `d1496ddcb7babdd8e303160e981c44776562e3b5a2a815469f951df8d20153d3` on
`964626c3`; no p02 code). Both new entries originate in the gated decision.

## Resolution updates for round R1 (appended; originals above are unchanged)

- `10B-P02-D1-R1-F1` — 2026-11-28 recheck r2: **fixed as a decision** (r2.1: plan has its own read keyed by the
  document's names, full live lists under product bounds, refusal over a bound, never a cut list; operation bound
  4,096; r2.8 cases). One remainder, `10B-P02-D1-R2-F1`.
- `10B-P02-D1-R1-F2` — 2026-11-28 recheck r2: **fixed as a decision** (r2.2: ready and in reach; `default` resolved
  by `unit_default_model` to a pinned pair). Verified: `resolve_model_on` has one caller, the create path
  (`company_agent.rs:138`), from the placement department; `unit_default_model` walks the chain
  (`init_schema.sql:16227`).
- `10B-P02-D1-R1-F3` — 2026-11-28 recheck r2: **fixed as a decision** for a fully stated sponsor set (r2.3). I
  checked the order against `clear_sponsor_on` for: new decider with the old one dropped, an informed sponsor
  promoted, the set emptied, a first set on a unit with none, and an unchanged decider with a changed informed
  list; none meets the successor condition, so dropping the successor field is sound. One remainder,
  `10B-P02-D1-R2-F2`.
- `10B-P02-D1-R1-F4` — 2026-11-28 recheck r2: **fixed as a decision** (r2.4). Verified: `restore_department_on`
  restores one unit, refuses under an archived parent and leaves children archived
  (`department/archive.rs:360-404`). `skipped` outside the digest is safe: a restore or an archive between plan
  and apply changes the operations, so the digest moves.
- `10B-P02-D1-R1-S1` — 2026-11-28 recheck r2: **taken**, all five items (r2.5–r2.7).

## 10B-P02-D1-R2-F1 — Every list of a named unit is read and bounded even when the document does not state it; the root's members are everyone in the company

- **Classification:** actionable defect, low, correctness (remainder of R1-F1).
- **Evidence:** r2.1: each named unit that exists is read with "all its members, all its role holders … one past
  the product bound … and a list over its bound refuses the whole plan with `blueprint.too_large`".
  `MAX_DEPARTMENT_ROSTER_ENTRIES` is a display cut ("this never bounds an authorization lookup",
  `ports/department.rs:20-22`), not a cap on membership, and a root unit's members are the company's people
  (plan 04; `department_members.root_user_id`). So a document that describes the root in place, or names any unit
  with more than 500 members, is refused whatever it states — including a document that cannot state the list at
  all (`members` on a root is `blueprint.root_membership`). A company of 501 people could plan nothing at its
  root in place.
- **What would close it:** read a list only when the document states it or the plan needs it (for a root, its
  agent members only, as p01's read does; a unit's members when `members` is stated or an agent is written under
  it — and for that last case an existence check per agent is enough), and apply the bound and its refusal to
  lists so read. Add the case: a unit over the bound with a document that does not state `members` plans.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-11-28 open.

## 10B-P02-D1-R2-F2 — A sponsor set stated in part has no decided meaning

- **Classification:** actionable defect, low, architecture / document semantics (remainder of R1-F3).
- **Evidence:** r2.3 defines "the document's stated set = `decider` plus `informed`" and proves the order for that
  case. `decider` and `informed` are separately optional (p01 `SponsorsSpec`), and p01's export states `decider`
  alone when a goal has no informed sponsor. Undecided: (a) `decider: C` with `informed` unstated, live decider A —
  the owner demotes A to an informed sponsor, so the unstated list changes; whether A stays (and the plan says so)
  or is cleared is not said; (b) `decider: ""` with `informed` unstated and live informed sponsors — holders
  without a decider, which r2.3 refuses only for a *stated* non-empty `informed`; (c) `informed` stated containing
  the live decider with `decider` unstated — the owner cannot demote by re-assigning; (d) `informed` stated, no
  live decider and `decider` unstated. 02B.3 says an unstated field is untouched, which (a) cannot honor as
  written.
- **What would close it:** define the effective set (stated value, else the live one, for each of the two) and
  apply the r2.3 refusals to it; say for (a) that the previous decider remains as an informed sponsor and that
  the plan shows it, or that the document must state `informed` when it changes the decider. Add the four cases
  to `blueprint_plan_`.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-11-28 open.

---

# Round `10B-P02-D1-R3` (recheck of decision revision r3, 2026-11-28)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P02-D1 r3 — changes from r2";
batch B1; stage architecture-gate recheck; note `10B-P02-D1-R3`; reviewer Fable 5.2 (`claude-fable-5-2`), low
reasoning effort as run; phase `10B-P02`; same worktree; decision revision `10B-P02-D1 r3` (TASK.md sha256
`e3f2c655…7bf2869`; snapshot digest `d1496ddcb7babdd8e303160e981c44776562e3b5a2a815469f951df8d20153d3` on
`964626c3`; no p02 code).

## Resolution updates (appended; originals above are unchanged)

- `10B-P02-D1-R2-F1` — 2026-11-28 recheck r3: **fixed as a decision** (r3.1: a list is read only when stated; a
  root's members never; plan's own bound `MAX_PLAN_LIST_ROWS` 2,000 with a refusal; membership of a written agent
  from the agent's placements; three cases added).
- `10B-P02-D1-R2-F2` — 2026-11-28 recheck r3: **fixed as a decision** (r3.2: effective set per field, refusals on
  it, a replaced decider dropped unless the effective `informed` lists it, four cases tabled and tested). Row 1
  checked against `clear_sponsor_on`: after the new decider is assigned, clearing the demoted one meets no
  successor condition.

## 10B-P02-D1-R3-S1 — Optional: promoting a live informed sponsor with `informed` unstated

- **Classification:** optional suggestion, document semantics; not blocking. To be looked at in the batch review.
- **Evidence:** r3.2 read literally: `decider: C` stated, `informed` unstated, live informed `[C, I]` gives an
  effective `informed` that contains the decider, which is `blueprint.invalid`. That is decided and deterministic,
  but it refuses the most natural way to promote a sponsor, and the owner supports it directly
  (`assign_sponsor_on` promotes on re-assign).
- **Suggestion:** take the stated decider out of an *unstated* effective `informed` (so the promotion plans as one
  `AssignRole` and a `ClearRole` of the old decider), keep the refusal for a *stated* `informed` that lists the
  decider, and add the case to `blueprint_plan_` whichever way it is decided.
- **Resolution history:** 2026-11-28 open, optional.

# Round `10B-P02-B1-R1` (batch review, plan and diff, 02A–02D, 2026-11-29)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) sections "Gate result and implementation
refinements", "B1 implementation", "Verification mapping", "B1 checks"; batch B1; stage batch review (plan and
diff); note `10B-P02-B1-R1`; reviewer Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run; phase
`10B-P02`; same worktree; artifact digest `6d337a91b6710e1a53821edd237751a65c3377de5a4c489fcc1f45ab5b8f354a` on `964626c3`
(excluding `plan/10-blueprints/phases/p02/docs`).

## Resolution updates (appended; originals above are unchanged)

- `10B-P02-D1-R3-S1` — 2026-11-29 batch review: **taken** as refinement 1 (`plan/roles.rs::sponsor_set`: an
  unstated `informed` is the live informed minus the effective decider; a stated `informed` naming the decider
  stays `blueprint.invalid`; case in `blueprint_plan_roundtrip_of_a_goal_with_a_decider…` and
  `…refuses_sponsor_sets…`). Closed.

## 10B-P02-B1-R1-F1 — A `desks` entry (or any other entity) at a unit's own-desk address is not refused

- **Classification:** actionable; correctness against a decided requirement; severity medium.
- **Requirement:** notice `10B-C001` item 2 and gate `10B-P02-D1` D1.3 (TASK.md line 83): "a `desks` entry at a
  unit's own-desk address is `blueprint.conflict` (\"state it under `desk`\")".
- **Evidence:** `src/application/blueprint/plan/channels.rs::desk` (line 152) resolves the slug with `channel()`,
  which accepts any primary desk address owned by the unit; nothing compares the found channel with the unit's
  `own_desk` (`own_desk` is referenced only in `channels.rs:95-128` and `units.rs:246`). An existing unit's own
  desk listed under `desks` therefore plans as an ordinary `UpdateDesk` (and may be stated twice, under `desk`
  and `desks`, giving two operations on one row). For a unit the plan creates, the own desk's address (the unit
  slug, or `desk.slug`) is not live, so `desks: [{slug: <unit slug>, name: …}]`, a room or a new agent at that
  slug plans a second create at the address `CreateUnit`/`SetUpOwnDesk` takes; p01 parse claims the own address
  only when `unit.desk` is stated (`parse.rs:388-394`). Apply would meet the owner's address conflict after the
  preview showed no refusal. No test covers it (`grep -n "under .desk"` in the planner and tests: none).
- **Impact:** a previewed plan that p03 cannot apply, and the own desk editable through the wrong field, against a
  decision two documents state.
- **Expected:** refuse a `desks` entry whose channel is the unit's own desk; treat the address a created unit's
  own desk will take as taken inside the document (desk, room, agent, other unit); a `blueprint_plan_` case for
  an existing and for a created unit.
- **Resolution history:** 2026-11-29 open.

## 10B-P02-B1-R1-F2 — The final reach check does not cover kept HTTP/workflow bindings or an unstated model

- **Classification:** actionable; correctness against gate r2.5; severity low.
- **Requirement:** gate r2.5: the plan "checks every resource the agent ends with against its final reach";
  owner `check_agent_reach_on` covers HTTP connections, MCP connections and skills, `check_agent_model_reach_on`
  the model connection (`unit_resources.rs:339,376`).
- **Evidence:** `plan/agents.rs::kept_tool` (line 350) returns any non-MCP live binding (`ResolvedTool::Kept`)
  without a reach check; `unstated_resources` (line 433) checks MCP tools and skills only; `model()` returns
  `Model::Unstated` for an existing agent with no check at all. `BindingRecord::Http` carries only alias and
  binding id, so the planner cannot know the connection's unit. The owner checks reach at publication/capture
  (`agent_publication/capture.rs:79,88`), not when a membership is removed, so a plan that removes the placement
  through which an agent reaches its HTTP connection or its pinned model applies cleanly and leaves an agent that
  can no longer publish, with no refusal in the preview. The reach tests
  (`blueprint_plan_reach_follows_the_placements…`, `…a_role_holding_counts…`) exercise MCP and skills only.
- **Impact:** narrow (needs a narrowing plan and an HTTP binding or model owned below the root), but it is the
  exact case r2.5 was added for.
- **Expected:** either carry the owning unit of an HTTP binding's connection and of the agent's model connection
  in the plan read and check both at the point and at the end (as MCP is), with a case each; or record at the
  decision the resources the final check leaves to the owner, and why that is safe for p03.
- **Resolution history:** 2026-11-29 open.

## 10B-P02-B1-R1-F3 — The plan read cuts named agents, skills and channels at the bound instead of refusing

- **Classification:** actionable; bound handling against gate r3.1; severity low.
- **Requirement:** gate r3.1 and the module doc of `blueprint_plan.rs`: over the bound the plan is
  `blueprint.too_large`, "never computed on a cut list".
- **Evidence:** `blueprint_plan.rs::read` calls `skills(…, MAX_PLAN_LIST_ROWS)`, `channels(…,
  MAX_PLAN_LIST_ROWS)` and `plan_agents` → `agents(…, MAX_PLAN_LIST_ROWS)`; each helper has `LIMIT bound + 1`
  ordered by slug or id, and nothing checks the returned length (only members, role holders, placements and room
  rosters are checked: `check_lists`, `check_rosters`, the placement count). A document may name more than
  2,001 existing agents without exceeding its own bounds (32 units × 128 members, plus reviewers and room
  rosters; only *written* agents are capped at 64). The rows past the cut are then missing, and the planner
  answers `blueprint.invalid` "the agent was not read; plan again" for a written agent (`units.rs:304`), or
  treats `already_member`/`permitted` as false. It fails closed, but with the wrong code, a remedy that cannot
  work, and a result that depends on slug order. The author lists `MAX_PLAN_AGENT_ROWS` as not exercised; this
  path is not listed.
- **Expected:** refuse with `blueprint.too_large` when a scoped read returns more than its bound (one check per
  read), so "was not read" stays an internal invariant.
- **Resolution history:** 2026-11-29 open.

## 10B-P02-B1-R1-F4 — Resolved tool aliases are not checked for duplicates

- **Classification:** actionable; correctness; severity low.
- **Evidence:** p01 parse refuses a duplicate only among *stated* aliases (`parse.rs:573`, `stated_alias`). An
  `mcp` grant without `alias` takes the operation name at plan (`agents.rs::mcp_tool`, `alias()`), and
  `tools()` collects the resolved list without comparing aliases. Two `mcp` grants for the same operation name
  on two connections, or one defaulted alias equal to an `existing` or stated alias, give an `UpdateAgent`/
  `CreateAgent` with two tools of one alias, which the owner's binding write refuses (aliases are unique per
  agent).
- **Expected:** refuse (`blueprint.invalid`, at the second grant) a resolved alias that repeats; one case.
- **Resolution history:** 2026-11-29 open.

## 10B-P02-B1-R1-S1 — Optional: sponsor additions before removals can meet the owner's limit of 16

- **Classification:** optional; not blocking.
- **Evidence:** `roles.rs::sponsors` assigns in `Phase::Place` and clears in `Phase::Unplace`; `assign_sponsor_on`
  refuses a 17th sponsor (`department.sponsor_limit`). A unit at 16 sponsors whose document swaps one plans an
  assignment that the owner refuses. The effective set is within 16, so the plan could refuse or reorder.
- **Suggestion:** record it for p03 (apply reports the owner's refusal) or refuse at plan when live + added
  exceeds 16 before removals.
- **Resolution history:** 2026-11-29 open, optional.

## 10B-P02-B1-R1-S2 — Optional: `CreateRoom` carries no roster, unlike the gate text

- **Classification:** optional; record for p03.
- **Evidence:** gate text names `CreateRoom {unit, slug, settings, roster}`; `channels.rs::room` emits
  `CreateRoom` without a roster followed by one `AddRoomMember` per member, while the product's `RoomCreate`
  takes settings and members together. Deterministic and digest-covered either way; the operation count for a
  new room grows by its roster.
- **Suggestion:** state the deviation in TASK.md so p03 maps it deliberately (creator membership of a new room
  included).
- **Resolution history:** 2026-11-29 open, optional.

# Round `10B-P02-B1-R2` (batch recheck, 2026-11-29)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) sections "B1-R1 corrections" and "B1-R2
checks"; batch B1; stage batch recheck; note `10B-P02-B1-R2`; reviewer Fable 5.2 (`claude-fable-5-2`), low
reasoning effort as run; phase `10B-P02`; same worktree; artifact digest `dcbd7a1db891eac4dc4897d05bf0e3c2b96660145d0c4df6e9dd7cf5702192cc` on `964626c3`.

## Resolution updates (appended; originals above are unchanged)

- `10B-P02-B1-R1-F1` — 2026-11-29 recheck: **fixed.** `channels.rs::desk` takes the unit's live `own_desk` and
  refuses the entry (`blueprint.conflict`, "state it under `desk`"); `mod.rs::stated_addresses` collects every
  agent, desk, room and alias address into `Index.claimed`; `units.rs::new_unit` refuses a new unit without
  `desk` whose slug is claimed (with `desk` stated, parse claims the own address, `parse.rs:388-394`). Test
  `blueprint_plan_refuses_a_desk_room_or_agent_at_a_units_own_desk_address` read: exact code and path for the
  existing unit, a room and an agent at a new unit's slug, and the freed case.
- `10B-P02-B1-R1-F2` — 2026-11-29 recheck: **fixed.** `BindingRecord::Http.connection_unit` read by a
  company-scoped LEFT JOIN (`enabled` → `unit_id`, `blueprint.rs:605-612`); `connection_unit`, `kept_tool` and
  `unstated_resources` check HTTP as MCP, and the live model's ready connection against the end reach when the
  model is unstated. Workflow tools have no unit (accepted as recorded). Test
  `blueprint_plan_a_removed_placement_checks_the_unstated_model_and_http_tools` read: both refusals on removal,
  HTTP refused and workflow kept when stated by name, empty plan without the removal, disabled connection refused.
  Residual, accepted: a live model with no ready connection is not checked (the owner resolves on create only).
- `10B-P02-B1-R1-F3` — 2026-11-29 recheck: **fixed.** `blueprint_plan.rs::within` on the three scoped reads; unit
  test at the bound and one past it. The TASK remark "no document can name that many" does not hold for agents
  (members, reviewers and rosters can name more than 2,000 existing agents), which is why the guard matters; no
  change needed in code.
- `10B-P02-B1-R1-F4` — 2026-11-29 recheck: **fixed.** `agents.rs::tools` refuses a repeated resolved alias at
  `tools[i].alias`; test `blueprint_plan_refuses_two_tools_whose_defaulted_aliases_meet` passes.
- `10B-P02-B1-R1-S1`, `-S2` — 2026-11-29 recheck: **recorded for p03** in TASK.md with reasons (S1 would reorder
  phases fixed by gate r2.3/r2.5). Accepted as deferred; p03 must handle `department.sponsor_limit` and the room
  roster mapping.
