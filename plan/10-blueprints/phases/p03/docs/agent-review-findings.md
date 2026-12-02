# Reviewer findings — phase 10B-P03 (Apply)

# Round `10B-P03-D1-R1` (architecture gate, decision revision r1, 2026-11-29)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) sections "Owner trace (03C)" and "Gate
10B-P03-D1 r1"; batch B1 (03A–03E); stage architecture gate; note `10B-P03-D1-R1`; reviewer Fable 5.2
(`claude-fable-5-2`), low reasoning effort as run; phase `10B-P03`; same worktree, HEAD `964626c3`; decision
revision `10B-P03-D1 r1` (TASK.md sha256 `4016905d3eb5237dcb5a9455cbc0644154b86d2a7a65d2dcbcd641b585120d34`; snapshot digest excluding the p03 docs `3bddce0b1839ee59442e93385cc3cb6632c9fe4467dcacd788aa77a84b29fcfd`; no p03 code).

## 10B-P03-D1-R1-F1 — The plan marks `UpdateUnit` with the unit's authority; its owner requires the parent's

- **Classification:** actionable; authorization contract between plan (accepted p02) and apply; severity medium.
- **Requirement:** 03B.4 (the owner's recheck is the rule, no second rule), 03C ("the owner function is the
  authority"), 02D (each previewed operation marked by whether the viewer could perform it).
- **Evidence:** `PostgresDepartments::update` (`src/adapters/persistence/department.rs:625-656`) authorizes with
  `require_parent_management_on` (`:91-99`: the role on the unit's **parent**); the use case does the same
  (`use_cases/department.rs:292`, `managed_parent`). The gate's trace says so and D1.4 extracts that body. The
  planner pushes `Operation::UpdateUnit` with `Authority::Unit(unit)`
  (`src/application/blueprint/plan/units.rs:124-132`), while archive, restore and roles use `structural` (the
  parent). So a lead of the target who changes its name, charter or escalation default sees `permitted: true` in
  the preview and is refused (`NotFound`) by step N of the apply. `authority` is inside `plan_digest`. D1.8's
  authorization case lists "a role change at the target needs the parent, while members, skills and agents need
  the target" and does not place unit settings. (I accepted the p02 annotation without tracing this owner; the
  defect is in the accepted p02 artifact and is found here.)
- **Impact:** preview and apply disagree on the commonest edit; p05's "Approve is disabled when the reviewer lacks
  authority" inherits the wrong mark.
- **Expected:** decide in the gate that the planner's authority for `UpdateUnit` becomes the owner's (parent, or
  Root for the root), as a change to the p02 artifact with a coordination notice (it changes digests);
  add to D1.8 a case that, per role and per step kind, the preview's `permitted` equals what the owner does in
  apply. Re-check the other marks against the trace while there (I checked budgets: unit, matches
  `unit_budgets::authorize_on`; roles: parent/root, matches `root_role_authority_on`).
- **Resolution history:** 2026-11-29 open.

## 10B-P03-D1-R1-F2 — No bound on how long an apply holds the company lock; owners carry their own timeouts

- **Classification:** actionable; bounded work and concurrency protocol; severity medium.
- **Requirement:** root and `src/` AGENTS.md (bound work at boundaries); 03E.1 ("one application, both callers
  see it"); D1.7.
- **Evidence:** the prefix sets `lock_timeout` 1 s and `statement_timeout` 5 s *per statement*
  (`company_level_authority.rs:93`); nothing bounds the transaction. A plan may hold 4,096 steps; each role step
  runs `follow_lead_on` and the company-wide `follow_reviewers::refresh_on` (`department/roles.rs:26-37`), each
  agent step a publication. Meanwhile every writer that takes `companies FOR NO KEY UPDATE` waits with its own
  ~1 s lock timeout and fails, including desk admission (`workflow/admission.rs:373`) and every management write.
  Owners the apply will call bring bounds the gate does not mention: agent authoring wraps its whole transaction
  in a 5 s wall-clock `bounded` (`agent_authoring/mod.rs:21`), which the extraction either drops or keeps;
  `update_channel_on` calls `bound_statements_on` (`channel_edit.rs:110,191`), which resets the transaction's
  `lock_timeout` and `statement_timeout` (2 s / 30 s by default) for every later step. For 03E.1, the second
  same-key apply waits on the company lock for 1 s; if the first runs longer it gets a lock-timeout error, not the
  application.
- **Impact:** an ordinary larger document can stall a company's ingress for its duration, with no stated limit,
  and the replay guarantee holds only for sub-second applies.
- **Expected:** decide (a) a wall-clock deadline for the apply transaction and what it returns; (b) what a waiter
  sees on lock timeout (a retryable code) and that 03E.1 is stated as "sees the application, or a retryable
  refusal and then the application"; (c) how owner-set transaction settings are handled across steps (reset after
  the step, or pass the apply's budget as `EditBudget`); (d) a measurement in D1.8 (the largest document the
  bounds admit, timed) so the limit is evidence, not a guess; lower `MAX_PLAN_OPERATIONS` for apply if needed.
- **Resolution history:** 2026-11-29 open.

## 10B-P03-D1-R1-F3 — `CreateAgent` names an owner the apply cannot call as written

- **Classification:** actionable; design completeness (extraction list); severity low.
- **Evidence:** D1.4 says "`create_agent_on` … none for create". `create_agent_on`
  (`workflow/provisioning_builder.rs:17-57`) is `pub(super)` in the workflow module, takes `invocation: Uuid` and
  derives the agent id from `ProvisioningKey::invocation(invocation)`, opens its own savepoint, and returns
  `Provisioned<Value>`, mapping `Conflict`/`BadRequest`/`NotFound` to `ProvisioningRefusal` and re-reading a
  taken slug. It also provisions the agent's workflow and default desk (`create_company_agent_on`,
  `company_agent.rs:69-115`) and publishes initially, so a created agent with stated tools is published twice.
- **Expected:** state what apply passes as the invocation key (and that it is unique per application and step),
  the visibility change or the thinner owner apply calls instead (`create_company_agent_on` is the shared
  creation), how a `ProvisioningRefusal` becomes `ApplyRefusal::Operation`, and that the desk and workflow the
  creation provisions round-trip through export (`blueprint_roundtrip_`) without appearing as planned changes.
- **Resolution history:** 2026-11-29 open.

## 10B-P03-D1-R1-F4 — "Every writer of a row the plan reads takes the company lock" does not hold

- **Classification:** actionable; a stated fact the protocol's correctness argument rests on (D1.3 step 5);
  severity low.
- **Evidence:** `rename_person_address` (`src/adapters/persistence/user.rs:211-250`) updates `addresses.slug`
  holding only the person's principal row; the plan read resolves every name through `addresses`
  (`blueprint_plan.rs::address_rows`). Integration consent (`integration_bindings.rs:225-264`) updates
  `workflow_http_connections`/`company_mcp_connections` rows without the company lock (auth columns and
  `revision` only, which the plan does not read). Verified as locking: department, role, member, room, channel
  edit, budget, agent save/publish/delete (`begin_authorized` → `authorize_target_on`), MCP catalog writes
  (`mcp.rs::lock_company`, `FOR UPDATE`), model connections (`company.rs:494`), HTTP connections, resource moves
  (skills included). Not traced by me: company membership removal/retirement and invite acceptance paths.
- **Impact:** small. Operations carry ids bound at the read, so a rename after the read changes nothing the steps
  act on, and a slug taken meanwhile fails a create on the address uniqueness, all-or-nothing. But the gate claims
  more than is true, and the stale guarantee (03E.3) does not cover a renamed person.
- **Expected:** correct the fact, state the two backstops (ids bound at read; unique addresses) as the argument
  for lockless address writers, and either add the rename race to `blueprint_apply_competing_` or list it as not
  exercised.
- **Resolution history:** 2026-11-29 open.

## 10B-P03-D1-R1-F5 — The empty-plan record contradicts 03's focused check without being recorded as a correction

- **Classification:** actionable; requirement deviation to record; severity low.
- **Evidence:** `03-apply.md` focused checks: "an empty plan writes nothing". D1.3 step 9 and D1.8: an empty plan
  writes the application row. I agree with the decision (03A.1 "one row per applied document", and a replay needs
  the row to answer `key_conflict`), but the gate does not say it departs from the original, and no correction
  to `03-apply.md` is planned. Related overstatement in D1.7: "the plan guarantees that every precondition an
  owner checks … was true at the read" is not so for open work at archive (`OpenWork::Refuse`), the sponsor
  limit, the spam interlock, a provisioning built-in that may not be added (`choices.rs::resolve`), and
  publication validity; the gate itself names two of these.
- **Expected:** mark the empty-plan record as a correction to 03 (and fix the focused-check wording in
  `03-apply.md` when the phase lands); reword D1.7 to list the owner refusals a valid plan can still meet.
- **Resolution history:** 2026-11-29 open.

## 10B-P03-D1-R1-S1 — Optional: say which step errors are refusals and which propagate

- **Classification:** optional.
- **Evidence:** `Operation { index, op, error: AppError }` takes any `AppError`; D1.7 also allows "a propagated
  `AppError`". p05 commits a refusal receipt for a refusal; a database or internal error must not become one.
  `create_agent_on` already draws this line (`provisioning_builder.rs:43-55`).
- **Suggestion:** `Conflict`/`BadRequest`/`NotFound`/`Forbidden` are step refusals; anything else propagates.
- **Resolution history:** 2026-11-29 open, optional.

## 10B-P03-D1-R1-S2 — Optional: effects of save-and-publish and of the operation-id setting beyond the step

- **Classification:** optional.
- **Evidence:** publication publishes the agent's whole draft, so an `UpdateAgent` of one field also publishes
  any earlier unpublished draft edit, while an agent the plan does not touch keeps its unpublished draft. The
  `openbot.administration_operation` setting is transaction-local and survives the savepoint's release, so in
  p05's action transaction later events would carry the application id.
- **Suggestion:** state both; for the second, restore the previous value after the record is written, or note it
  for p05.
- **Resolution history:** 2026-11-29 open, optional.

## 10B-P03-D1-R1-S3 — Optional: pin the kept-binding id in a test

- **Classification:** optional.
- **Evidence:** `choices::resolve` keeps a binding row only when the assignment names its id **and** the alias
  and `AgentToolChoice::from_source(source)` are equal (`agent_authoring/choices.rs:17-36`); otherwise it mints
  a new id and re-checks availability. Apply must therefore rebuild the exact choice from the live source for a
  `Kept` tool and for an unchanged MCP tool.
- **Suggestion:** assert in `blueprint_apply_` that binding ids of unchanged tools are equal before and after,
  and that a re-apply plans empty.
- **Resolution history:** 2026-11-29 open, optional.

# Round `10B-P03-D1-R2` (recheck of decision revision r2, 2026-11-29)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P03-D1 r2 — changes from
r1" (r2.1–r2.6); batch B1; stage architecture-gate recheck; note `10B-P03-D1-R2`; reviewer Fable 5.2
(`claude-fable-5-2`), low reasoning effort as run; phase `10B-P03`; HEAD `964626c3`; decision revision
`10B-P03-D1 r2` (TASK.md sha256 `7a01a25a1d2ebca57fdf221e16c4fa5d38d405a79a1722066755fdbb37661119`; COORDINATION.md r6, notice `10B-C002` r2 item 8); no p03 code.

## Resolution updates (appended; originals above are unchanged)

- `10B-P03-D1-R1-F1` — 2026-11-29 recheck r2: **fixed as a decision** (r2.1). `UpdateUnit` takes the structural
  authority; a role step at the root takes `Authority::Owner` (checked: `department/root.rs:13-25` refuses
  anyone but the owner); `permitted` takes `Viewer {managed, owner}`; the digest change is in notice `10B-C002`
  r2 item 8; the p02 planner edit is scoped to four files and falls to the p03 batch review; the per-step table
  matches the owners I read (create agent: `placement_target` in `insert_company_agent_identity_on`,
  `company_agent.rs:131`); `…_permitted_matches_apply` added to D1.8.
- `10B-P03-D1-R1-F2` — 2026-11-29 recheck r2: **fixed as a decision** (r2.2): 10 s wall-clock deadline checked
  before each step with its own refusal; prefix bounds re-asserted before each step from the shared constants;
  `55P03` at the prefix is `409 blueprint.busy` and a retry replays; 03E.1 restated and tested both ways; timed
  measurement in the B1 checks. A step in flight at the deadline is bounded by the 5 s statement timeout, which is
  acceptable.
- `10B-P03-D1-R1-F3` — 2026-11-29 recheck r2: **fixed as a decision** (r2.3): apply calls
  `create_company_agent_on` (`company_agent.rs:69`, `pub(crate)`, the creation `create_on` at `:310` and the
  builder both call) with a fresh id and `AgentCreationPlacement::Complete`; authority and model reach are inside
  it. Checked in code.
- `10B-P03-D1-R1-F4` — 2026-11-29 recheck r2: **fixed** (r2.4): fact corrected, argument stated, rename race
  listed as not exercised.
- `10B-P03-D1-R1-F5` — 2026-11-29 recheck r2: **fixed** (r2.5): correction to 03 recorded; D1.7 reworded with the
  owner refusals a valid plan can meet.
- `10B-P03-D1-R1-S1`, `-S2`, `-S3` — 2026-11-29 recheck r2: **taken** (r2.6). Clearing the operation-id setting
  with `''` works with `record_on`'s `NULLIF(…, '')` (`department/audit.rs:103`).

# Round `10B-P03-B1-R1` (batch review, plan and diff, 03A–03E, 2026-11-29)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) sections "B1 implementation progress",
"Verification mapping", "B1 checks"; batch B1; stage batch review; note `10B-P03-B1-R1-N1`; reviewer Fable 5.2
(`claude-fable-5-2`), low reasoning effort as run; phase `10B-P03`; same worktree; artifact digest `feb08398d60e7c2fd4dfa3b943cb6e6a5cb3dc3c29921f4d59a4becc35bba46f` on
`964626c3` (excluding `plan/10-blueprints/phases/p03/docs`).

## 10B-P03-B1-F1 — Apply opens a desk to the public without the product's spam interlock

- **Classification:** actionable; an owner validation the apply skips (03B.4, refinement 4); severity medium.
- **Requirement:** 03B.4 (each operation through the existing owner, no second copy and no weaker one); gate
  D1.4 / r2.7 (apply reports the spam interlock as the step's refusal).
- **Evidence:** the product's desk create and update check `check_spam_interlock(&write, …)` =
  `SpamScanning::check_public_ingress(write.is_public(), confirmed)` in the use case
  (`src/application/use_cases/channel.rs:133-139, 285, 544`). Apply calls the persistence owners directly
  (`create_channel_on`, `update_channel_on`) with a `ChannelWrite` whose `participant_emails` carries
  `PUBLIC_PARTICIPANT` for `access: public` (`blueprint_apply.rs::participants`, `settle`, `change_channel`),
  for `CreateDesk`, `UpdateDesk` and `SetUpOwnDesk`. The only `check_public_ingress` in the file is the agent's
  (`validate_agent_on`, line 645). The command already carries `spam`. So on a server with spam scanning
  unavailable, a document makes a desk public with no confirmation, which the product refuses; the same document
  with a public *agent* is refused. No test applies a public desk.
- **Impact:** a safety interlock of the product is bypassed through a new entry point.
- **Expected:** run the same check (the shared function, not a copy) for every channel write apply builds, as a
  step refusal; a `blueprint_apply_` case with `SpamScanning::Unavailable` and a public desk (create and
  update). While there, state which other use-case validations apply relies on parse for
  (`ChannelWrite::normalize`, `check_room_settings`, `DepartmentWrite/Edit::normalize`).
- **Resolution history:** 2026-11-29 open.

## 10B-P03-B1-F2 — `apply_step` is 270 lines with the largest future in the binary; the file is past 1,000 lines

- **Classification:** actionable; `src/AGENTS.md` (a function past ~80 lines is split; a file past ~1,000 lines
  becomes a directory module; keep the async chain shallow); severity low.
- **Evidence:** `src/adapters/persistence/blueprint_apply.rs` is 1,183 lines; `apply_step` runs from line 298 for
  270 lines as one `match` with the bodies inline; `logs/b1-stack-frames.txt` line 1: `apply_step` 84 KiB, the
  largest frame listed (next 46 KiB). The stack budget passes at 2 MiB today, with no "before" number.
- **Expected:** one helper per step family (units, skills, agents, roles and members, channels, rooms, budgets),
  `apply_step` as the dispatch; split the file (for example `blueprint_apply/{mod,agents,channels,record}.rs`);
  re-measure the frame and record it.
- **Resolution history:** 2026-11-29 open.

## 10B-P03-B1-F3 — `channel_on` reads a channel by id with no company predicate

- **Classification:** actionable; tenant-scoping rule of `src/adapters/persistence/AGENTS.md`; severity low.
- **Evidence:** `blueprint_apply.rs::channel_on`: `"{CHANNEL_SELECT} WHERE channel.id = $1"`, used for
  `SetUpOwnDesk`, `UpdateDesk` and `UpdateRoom`. The ids come from the company-scoped plan read or
  `own_desk_on`, and `update_channel_on` re-checks ownership, so it is not exploitable today; the rule asks for
  the tenant in every predicate so that it does not depend on the caller.
- **Expected:** add `channel.company_id = $2`.
- **Resolution history:** 2026-11-29 open.

## 10B-P03-B1-F4 — Two checks the gate promised are not there, and one is narrower than stated

- **Classification:** actionable; verification against gate r2.1 and r2.2; severity low.
- **Evidence:** (a) r2.1: "for the owner, root admin, target lead and parent lead, **each step kind's**
  `permitted` equals whether apply … commits". `blueprint_apply_authorization_permitted_matches_apply` covers a
  skill create, a unit update and a reviewer assignment (plus a root role); not unit create, archive/restore,
  members, agent create (`Unit`) or update (`Authority::Agent`), desks, rooms or budgets. The narrowing is not
  in the "Not exercised" list. (b) r2.2: "the competing test covers both: a wait under 1 s, and a holder over 1 s
  answered by busy, then a replay". Only the first exists; the busy answer is listed as not exercised although
  the `holding` helper used by the 03E.4/5 tests can hold the prefix past 1 s. (c) `ApplyRefusal::Deadline` is
  untested (listed).
- **Expected:** extend (a) to at least one step per authority class (`Unit(parent)` create, structural archive,
  `Unit` member/desk/room/budget, `Agent`), or record the narrowing with the reason; add (b); (c) may stay not
  exercised if recorded as accepted.
- **Resolution history:** 2026-11-29 open.

## 10B-P03-B1-S1 — Optional: a lock timeout inside a step can come back as an operation refusal

- **Classification:** optional; for p05.
- **Evidence:** r2.6 says lock timeouts after the prefix propagate as `Err`. `run_on` classifies by `AppError`
  variant, and owners that map database errors through `company_level_authority::database` turn 55P03/40P01
  into `Conflict`, which `run_on` reports as `ApplyRefusal::Operation`. The HTTP path rolls back either way; p05
  would commit a refusal receipt for a transient wait.
- **Suggestion:** note it in the p05 handoff, or mark busy conflicts so `run_on` propagates them.
- **Resolution history:** 2026-11-29 open, optional.

## 10B-P03-B1-S2 — Optional: recheck target management before the plan read in `apply_on`

- **Classification:** optional; defense in depth.
- **Evidence:** `apply_on` reads and plans, returns `Refused`/`Stale {fresh digest}`, and only then calls
  `management_role_on(Unit(target))`. Through the use case a non-manager never arrives; a caller of `apply_on`
  that skipped it (p05's effect) would get the plan's refusals and digest for a unit the actor does not manage.
- **Suggestion:** move the role lookup to right after the replay check.
- **Resolution history:** 2026-11-29 open, optional.

## Correction to `10B-P03-B1-F3` (same round, 2026-11-29)

- The finding cites "the tenant-scoping rule of `src/adapters/persistence/AGENTS.md`". Rechecked: that guide
  states the principle for keys and join tables ("every side must be proven to belong to the same tenant",
  lines 21-24), not a literal rule that every query predicate carries the tenant. The basis for F3 is that
  principle and the batch's own practice (every other query in `blueprint_plan.rs` and `blueprint_apply.rs`
  filters on `company_id`; `stored_write` does). Severity stays low; the expected change is unchanged.

# Round `10B-P03-B1-R2` (batch recheck, 2026-11-29)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) sections "B1-R1 corrections" and "B1-R1
correction checks"; batch B1; stage batch recheck; note `10B-P03-B1-R2-N1`; reviewer Fable 5.2
(`claude-fable-5-2`), low reasoning effort as run; phase `10B-P03`; artifact digest `c8d3fadf1952bb1266f7807551640db20bda3e57fbe1721f88bca4406c267ca5` on `964626c3`.

## Resolution updates (appended; originals above are unchanged)

- `10B-P03-B1-F1` — 2026-11-29 recheck: **fixed.** `blueprint_apply/channels.rs::interlock` calls the use
  case's `check_spam_interlock` (now `pub(crate)`, one copy) with no confirmation, before `create_channel_on`,
  `create_room_on` and in `update_on` (update desk, update room, set up own desk). An unrelated edit of a desk
  that is already public is refused too on such a server, as the product's save is. Test
  `blueprint_apply_a_public_desk_needs_spam_scanning_like_the_product` passes.
- `10B-P03-B1-F2` — 2026-11-29 recheck: **fixed.** Directory module of six files, the largest 360 lines;
  `apply_step` is a synchronous dispatch returning each step's boxed future; frames 19 KiB (`apply_step`) and
  15 KiB (`apply_on`) in `logs/b1r2-stack-frames.txt`.
- `10B-P03-B1-F3` — 2026-11-29 recheck: **fixed** (`channel.company_id = $1 AND channel.id = $2`).
- `10B-P03-B1-F4` — 2026-11-29 recheck: **fixed.** The permitted-matches test is widened (author: 15 kinds,
  exact kind set, with the four excluded kinds and the reason in TASK.md); the busy-then-retry-then-replay case
  and a deadline case exist and were read in full; both assert no application row before the retry or after the
  deadline, and the deadline case asserts the operation-id setting is reverted.
- `10B-P03-B1-S1` — 2026-11-29 recheck: **taken** (`is_busy` on the shared `BUSY` message; `run_on`
  propagates it). Not exercised inside a step, as recorded.
- `10B-P03-B1-S2` — 2026-11-29 recheck: **taken** (role lookup right after the replay check).
