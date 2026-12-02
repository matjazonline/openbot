# 10B-P05 — Builder agent and approval

## Identity

- Plan `plan/10-blueprints/`, phase p05 (`05-builder-agent-and-approval.md`), workflow
  implement-opus-reviewed-2_4, record root `plan/10-blueprints/phases/p05/docs/`.
- Root = author A: Opus 5.5 (`claude-opus-5-5`). Reviewer B: Fable 5.2 (reports effort low; medium requested,
  not controllable, disclosed), agent `a3953935b8f2e5cc0` (same reviewer as p01–p04).
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `964626c3`. Starts from the
  accepted p04 artifact `71a53c941d923cea63aed660b9e42ac8d5a7fdca47c4a4937cbbb5bdc2decaf2` (uncommitted working
  tree; p01–p04 files are prerequisites — the p05 batch diff is against that artifact).
- Authorizations: user "when this plan is complete, commit and start with next plan"; plan 10 decisions of
  2026-11-28 (README): proposals 1, 2, 4, 5 confirmed; proposal 3 declined (Agent Builder keeps `create_agent` and
  `create_desk_for_agent`; p05 adds the blueprint tools and removes neither). No commit of plan 10 without the
  user's word.
- IDs `10B-P05-…`.

## Coordination

- `plan/10-blueprints/COORDINATION.md` r16 (last checked 2026-11-30, before `10B-P05-B2-R1`). Notices targeting
  p05, all to be satisfied here:
  - `10B-C001` r2 (format contract): acknowledged; p05 reads and writes documents through the p01 types.
  - `10B-C002` r2 (plan contract): acknowledged; p05 plans with origin `Agent`.
  - `10B-C003` r1 (apply's caller contract): p05 is its first agent caller — the agent origin, the actor path
    (items 3, 4) and the refusal receipt.
  - `10B-C004` r1 (binding/schedule list semantics, v1 exclusions, new codes): acknowledged; the Builder's prompt and
    tool results use them.
  - `10B-C005` r1 (what a carried procedure can be): acknowledged; agent origin carries no procedure (proposal 2),
    so p05 only binds.
  - p05 publishes `10B-C006` r5 (B1) and `10B-C007` r1 (B2, the Builder's tool contract for p06 and p07).

## Requirements

`plan/10-blueprints/README.md` (decisions 1–8, design 1–10, proposals 1, 2, 4, 5),
`05-builder-agent-and-approval.md` batches 05A–05D and focused checks; AGENTS.md at root, `src/`,
`src/application/`, `src/adapters/`, `src/adapters/persistence/`.

## Trace (2026-11-29): the spec against the code

Read-only Explore agent; root checks the points the gate relies on (marked ✓ when checked). Line numbers in the spec
are stale; real ones below.

- **T1 tools.** `ProvisioningKind` (`application/workflow/provisioning.rs:67`) = ListAgents (Read), CreateAgent,
  CreateDeskForAgent (Write); Reconcile for all. `builtin_provisioning_snapshot` :123 (comment "never an approval"
  :120–122); `MAX_LISTING_BYTES` 48 KiB :60; reserved names via `is_builtin_provisioning_tool` :97 /
  `is_reserved_tool_name` :103. `provisioning_status` (`adapters/persistence/workflow/provisioning.rs:98`) lists the
  supported contracts. `ApprovedActionPolicy` (`application/agent/mod.rs:93`) has no approval field.
- **T2 `AgentBuiltinTool`** (14 variants) exhaustive sites: `agent_capability.rs:98,116,134`;
  `agent_publication/tools.rs:216`; `workflow/agent.rs:99,548`; `agent_contract.rs:67`; `exactness_tests.rs:9-45`;
  authoring catalogue `agent_authoring/catalog.rs:272` (provisioning tools deliberately absent).
- **T3 provisioning adapter.** `requester_on` :339 (root walk; manual/schedule actor; message author only if
  application-origin person; else None). `authorize_requester` :310 (`AnyUnit`). `ProvisioningEffects::apply` :230
  gates every kind on requester + AnyUnit before its match (:240-246); runs in the dispatch transaction; refusal →
  `Ok(tool_error)` and the caller commits marker + receipt (`action_dispatch.rs:241-250`); test
  `provisioning_dispatch_tests.rs:377`. `ProvisioningActionAuthority::lock_current` :64-90 hard-codes
  `approval_required: false`. `ProvisioningActions::call_tool` :384 maps `ApprovalRequired` to `Internal`.
  `list_company_agents` (`provisioning_directory.rs:17`): agents scoped to the requester, models company-wide,
  truncated by bytes.
- **T4 run unit.** `workflow_run_scopes` (schema :21404): several `own` rows (base `acting_principal_id IS NULL` +
  per manifest agent). Convention for the run's unit: `acting_principal_id IS NULL AND access='write'`
  (`unit_budgets.rs:214`). No helper. SQL `unit_reaches(company, start, unit)` (:16052) = `unit` is `start` or an
  ancestor, so `unit_reaches(c, candidate, own)` = candidate at or below own.
- **T5 management.** `authorize_target_on` (`management.rs:26`); `ManagementTarget` = AnyUnit, Root, Unit, Agent,
  DefinitionCreation, Definition.
- **T6 approval.** `approved` (`decision_approvals.rs:8`) matches company, run, execution, `action_approval`,
  invocation, argument and operation digests, `choice='approve'`, wait completed; returns no `submitted_by`.
  `park` :55 returns None (→ `ApprovalRequired`, nothing written) on no `approval` input, past deadline, exhausted
  continuations, unresolved reviewers. **`approvers` :109-126 admits only company admin/owner persons.**
  `submit` :204: approve → `reopen_job`; reject → `fail(.., "approval_rejected")`. **`fail` :227 maps only
  http/mcp/messaging resource kinds; other kinds → `Err(invalid())`**, and CHECK `workflow_approval_event_kind`
  (schema :11580) lists only those families. Expiry calls `fail` from `wait_commit.rs:271`. The model receives
  nothing on reject/expiry: the step fails terminally (`route_parked_failure` or `run_failed_on`); feedback stays in
  `workflow_decisions.feedback`. Dispatch approval = binding context OR current authority
  (`actions/authorization.rs:129`); a lowered binding cannot lower a `true` authority.
- **T7 registration.** `direct_registration_with_locks_on` (`agent_publication/tools.rs:158`): every Builtin
  `approval_required: false` (:167).
- **T8 reviewers.** `resolve_on` (`reviewer_resolution.rs:20`): principals literal; roles from admission-captured
  `workflow_run_role_bindings` (decides, person holders); an agent holder or none → `NoHolder` → no park.
- **T9 locks.** `AccountPrefix` (`action_account_hints.rs:10`): run actor, requester, optional reviewer, per purpose;
  for Dispatch a recorded decision (`approval_accounts.rs:107` `Recorded`) adds no account — the approver is not
  locked today. Wait-sample pattern: `provisioning_requester_lock_tests.rs:6`.
- **T10 decision page.** `workflow_decision.rs:38-102` is subject-generic: header, reviewers, artifact SHA-256,
  pretty JSON of `view_proposal` (`decision_approvals.rs:168`: invocation, operation, target, frozen arguments,
  digests). No per-kind rendering.
- **T11 composer.** `AgentWorkflow` (`templates/agent_workflow.rs:52`) has no approval on `draft`; pattern to copy:
  `review_gate`/`with_reviewer` (:401, :472). `registry.static_reviewers` (`registry/actions.rs:36`, :209) requires
  reviewer refs rooted at `params`.
- **T12 Builder.** `agent_builder_definition` (`builtin_agent_library.rs:52`), prompt :21, test :120 (grants equal
  three names in order; ten prompt clauses). Copy: `copy_from_library` (`company_agent.rs:387`) →
  `prepare_library_agent_on` (`channel.rs:772`) copies built-in bindings; desk binding from
  `ReplyMode::agent_workflow()` (no approval parameter).
- **T13 blueprint.** `Origin::Agent {own_unit, selected_agents}` (`operation.rs:637`); only `ProcedureSource`
  exists of the four agent rules. `ApplyCommand` (`ports/blueprint.rs:508`) has no origin/run/invocation/proposer;
  `Application {id, operations, replayed}`. `blueprint_applications` (schema :18236) admits origin agent with
  `run_id, invocation_id, proposer_principal_id, proposer_label` (CHECK all-or-none). `record_on` writes `'person'`
  (`record.rs:142`), fingerprint hard-codes it (:29). `apply_on` (`blueprint_apply/mod.rs:84`) re-plans with
  `Origin::Person` (:119). `begin_department_write` (`department.rs:229`) opens its own transaction.
- **T14 tests.** `Deployment` (`message_ingress_tests.rs:66`, `ScriptedLlm`, `LlmTurn::tool_call`); approval
  submit example `role_sponsor_runtime_tests.rs:205-226`; protected agent tool flow `agent_runtime_tests.rs:776`
  (Fixture); `workflow_action_approval_identical_operation_new_call_id_reuses_one_receipt`
  (`action_approval_review_tests.rs:171`, remote HTTP).

## Batches

- **B1 = 05A + 05B**: the read and plan tools, the protected apply tool, the approval mechanics it needs, the agent
  origin through plan, apply and the record.
- **B2 = 05C + 05D**: approval configured on an agent's workflow, the decision page's plan view, the Builder.
- One gate (`10B-P05-D1`) covers the costly decisions of both batches before B1.

## Gate 10B-P05-D1 r1 (2026-11-29)

Root (= A) resolved the trace's blockers from the spec's stated intent, not with the user: 05B.4 names the approver
"a person and a current company member" and 05C.2 a goal unit's sponsor or a department's human lead (D1.4); 05B.9
says the Builder revises from the reviewer's feedback and a revised document is a new invocation (D1.5).

### D1.1 Tool kinds and trust
- `ProvisioningKind` gains `ReadUnitBlueprint` and `PlanBlueprint` (Read) and `ApplyBlueprint` (Write); all
  Reconcile; trusted snapshots from `builtin_provisioning_snapshot`, whose comment is corrected. `AgentBuiltinTool`
  gains the three variants, swept through every T2 site; names join the reserved names and `provisioning_status`.
- `ApplyBlueprint` always requires approval from the trusted side: registration writes `approval_required: true`
  for it, and `ProvisioningActionAuthority::lock_current` returns `true` for it. Dispatch ORs the binding with the
  current authority (T6), so a stored binding that says `false` still parks; it cannot lower the requirement.
  *Differs from 05B.2's "refused at dispatch"*: refusing adds no safety over parking. The focused trust check
  asserts the park and no effect.
- `ProvisioningActions::call_tool` maps `ApprovalRequired` (no approval input, reviewers resolve to no person) to
  the tool error `provisioning.approval_required`, nothing written, instead of `Internal`.
- Invariant: `ApplyBlueprint` effects run only with an approving decision row for that invocation (D1.4).

### D1.2 Who may read and plan, and where (05A.2, 05A.3, 05B.6)
- Requester as today (`requester_on`, T3). The read and plan tools authorize the requester on
  `ManagementTarget::Unit(named unit)`; no requester or not managing → `workflow.provisioning_forbidden`.
- The run's unit is the base scope row (`acting_principal_id IS NULL AND access='write'`, the T4 convention), read
  by a new helper `run_unit_on`; none → refused. The named unit must be at or below it (`unit_reaches(company,
  named, run_unit)`), else `blueprint.outside_run_unit`, for read, plan and apply alike.
- `ProvisioningEffects::apply` keeps its requester gate for the existing kinds; the three new kinds branch before
  it (read/plan use the Unit check above; apply uses D1.4 and never consults the requester).

### D1.3 Agent origin through plan, apply and record (05B.6, 05B.8, C003)
- `Origin::Agent {own_unit, selected_agents}` is the plan's input for every agent call; `selected_agents` are the
  agents the run froze at admission. New refusal codes, enforced in `plan` so preview, tool and apply agree:
  `blueprint.outside_run_unit` (target not at or below `own_unit`), `blueprint.self_change` (the document states an
  agent that is one of `selected_agents`), `blueprint.public_access` (an agent's `open_to_public`, a desk's `public`
  access, or an outside address grant stated `true`/added). `blueprint.procedure_source` exists (p04). Codes are
  swept everywhere `ProcedureSource` appears (repo learning on stored codes).
- `ApplyCommand` gains `origin: ApplyOrigin` = `Person` | `Agent {own_unit, selected_agents, run, invocation,
  proposer, proposer_label}`; `apply_on` re-plans with the matching `Origin`; `record_on` writes `origin` and the
  four agent columns (the schema's CHECK already admits them); the fingerprint covers the origin.
- `Application` gains `created`: the addresses the apply created (units, agents, desks, rooms), for the receipt.

### D1.4 The approver is the actor (05B.4, 05B.5, 05B.7)
- In the effect, `ApplyBlueprint` loads the decision that approved its own invocation by `approved`'s predicate
  plus `submitted_by`; the principal must be a person and a current company member, else the tool error
  `blueprint.no_approver` (receipt, no effect). Its user is the `WorkflowActor` of `apply_on`.
- `approvers` (T6) keeps the admin/owner rule for every other protected action and admits any eligible member person
  for a provisioning action: each operation's owner rechecks the approver's authority (design 5), so no approver can
  do more than in the product. An approver who manages nothing the document touches gets a refusal receipt.
- Lock order: when the recorded decision is an approved `apply_blueprint`, `approval_accounts::action_on` returns
  the approver's account (today `Recorded` adds none), so it joins the sorted account union before company
  ownership. Inside the effect, the department write prefix's `lock_team` (not `begin_department_write`, which opens
  its own transaction) then finds the account already held. No inner guard after the shared helpers. A wait-sample
  test traces the order (`provisioning_requester_lock_tests.rs` pattern).
- `apply_on` runs on the action transaction; its refusal rolls back its savepoint and dispatch commits the receipt;
  `locked_at` is the instant `lock_team` returned. A state change since the proposal → `blueprint.stale` receipt
  (05B.10).

### D1.5 Rejection returns the feedback; expiry ends the step (05B.9)
- `submit` with `reject` on a decision whose action target is `provisioning`: record the choice, reopen the job as
  approve does, audit `action_rejected`. The re-executed attempt reaches the same invocation; dispatch finds the
  settled rejection (a `rejected` lookup by `approved`'s predicate with `choice='reject'`) and commits marker and
  receipt with the tool error `provisioning.approval_rejected` carrying the reviewer's feedback. The model receives
  it as the tool result and may revise; a revised document is a new invocation and a new approval; the tool-round
  bound and `park`'s continuation bound limit the loop. Replays return the saved receipt.
- Expiry stays terminal: `fail` maps resource kind `provisioning` to family `provisioning`; the CHECK
  `workflow_approval_event_kind` gains `provisioning.approval_rejected` and `provisioning.approval_expired`
  (init migration edited in place; database reset per AGENTS.md).
- Other kinds keep today's reject path.

### D1.6 Bounded tool results (05A.4, 05A.5)
- `read_unit_blueprint(unit)` returns the p01 export of the unit (as the requester, the export's own checks) and
  `available`: ready models, skills of the unit's chain, MCP connections of the chain with their operations, shipped
  templates, published procedures the unit's managers manage, role vocabulary. Bound: the whole result within
  `MAX_DOCUMENT_BYTES` (the document bound plan accepts); over it → a `too_large` result telling the model to read
  one sub-unit at a time. `available` lists are each bounded and say when truncated.
- `plan_blueprint(target, document)` returns digest, operations (long texts as byte counts), refusals, within
  `MAX_LISTING_BYTES` with `truncated`.

### D1.7 Approval on an agent's workflow, the page, the Builder (05C, 05D)
- `AgentWorkflow` can put `approval: {reviewers: {ref: /params/approvers}, deadline}` on `draft`, the
  `approvers` binding parameter added to `parameter_schema` (registry requires params-rooted reviewers). Values are
  people or roles (the existing reviewer selectors).
- The Builder's library copy sets that parameter on its direct binding: default role selector `lead` of the unit it
  is copied into (`sponsor` in a goal unit), editable by whoever manages the binding.
- The decision page renders an `apply_blueprint` intent with a plan computed for the viewer from the frozen
  arguments: operations grouped by unit, tool grants and budgets called out, the operations the viewer may not
  perform (`permitted`), staleness against the frozen digest; approve disabled when stale or not all permitted.
  The apply remains the check.
- The Builder holds `list_company_agents`, `create_agent`, `create_desk_for_agent` (proposal 3 declined) and the
  three blueprint tools; prompt per 05D.1.

### Failure modes and verification (focused checks per spec, adapted)
- Two reviewers settle one approval: one wins (existing decision revision CAS); the other is a conflict.
- Approver's role removed while the apply waits: the owners' recheck under the lock refuses (receipt, no effect).
- Same call replayed under a new model call id reuses one receipt; a worker lost after approval and before commit
  leaves exactly one application (marker + receipt + effect share one transaction; Reconcile).
- No approving row in the effect → `blueprint.no_approver`, no effect (trust check, called directly).
- Checks: `blueprint_tool_read_`, `blueprint_tool_scope_`, `blueprint_tool_apply_` (Deployment harness),
  `blueprint_tool_agent_origin_`, `blueprint_tool_trust_`, `blueprint_approval_competing_`,
  `blueprint_approval_locks_`, decision-page rendering, Builder grant-and-prompt test; final p05 gate per batch.

## Gate 10B-P05-D1 r2 (2026-11-29): amendments after `10B-P05-D1-R1`

r2 = r1 with these changes; where they differ, r2 governs.

- **F1 → D1.4a, the apply's transaction bound.** The `apply_blueprint` effect still runs on the action transaction
  (one transaction for effect, marker and receipt: no reconcile window). For that one contract `local` starts
  `WriteBound` with `LeasePolicy::blueprint_apply_bound()` = `min(lease / 3, APPLY_DEADLINE + 1 s)`, which is 10 s at
  the production 30 s lease, instead of `attempt_bound()`'s 2 s. This holds the company lock no longer than the
  product's own blueprint apply does (`APPLY_DEADLINE`, p03). The raised-limit rule (AGENTS.md) is met:
  - `apply_on`'s `APPLY_DEADLINE` (from `locked_at`) refuses with a receipt before the transaction bound.
  - The p03 timing test and a B1 stack-budget run (`blueprint_tool_`) stay in CI.
  - Every other local action keeps `attempt_bound()`.
  - Rejected alternative: a separate seat for the write (marker, apply, receipt in three transactions). It needs a
    durable refusal outcome and a new reconcile path for a local kind.
- **F2 → D1.6 r2, bounds.**
  - Results: `read_unit_blueprint` must fit an action result (65,536 canonical bytes, `validate_action_result`).
    Over that, it returns `too_large` naming the unit's child units to read one at a time. `available` lists are
    bounded and flag truncation. `plan_blueprint` keeps `MAX_LISTING_BYTES` with `truncated`.
  - Arguments: `document` is a JSON object (the document value, parsed through the JSON encoding). Arguments are
    frozen at 65,536 bytes, so an agent's document is under 64 KiB, a quarter of `MAX_DOCUMENT_BYTES`. This limit
    is recorded for p06's docs and the Builder's prompt: a larger setup is proposed in parts.
- **F3 → D1.3 r2, agent rules over planned operations, not stated fields**, so an export restated unchanged is not
  refused:
  - `blueprint.self_change`: an operation that changes a frozen agent: `UpdateAgent` of it, its placement
    (`Place`/`Unplace`), its unit membership, or a role assignment or clear naming it.
  - `blueprint.public_access`: an operation that opens outside access. That is an agent's `open_to_public` to true;
    a desk's `access` to `public`; a desk's or room's `third_parties` to true; or an `allowlist` entry added. It
    covers creates and updates.
  - `blueprint.outside_run_unit`: the target is not at or below `own_unit`.
- **F4 → D1.4/D1.5 keyed on the contract.** The member-approver rule, reopen-on-reject, the `Recorded` approver
  account and the raised bound apply only to the `apply_blueprint` contract, not to "a provisioning action".
- **F5 → D1.8 (new), checked before a person is asked.** For `apply_blueprint`, `ProvisioningActions::call_tool`
  validates before dispatch can park:
  - a requester who manages the target (D1.2), so a run started by mail cannot ask anyone;
  - the target at or below the run's unit;
  - the document parses;
  - a plan with origin `Agent` (viewer: the requester) has no agent-rule refusals and no format refusals, and its
    digest equals the argument `plan_digest`.
  Any failure is a tool error and nothing parks. This runs in its own read transaction under the read bound.
  Authority refusals that depend on the approver are left to the apply. "The requester is not consulted for the
  write" still holds: the requester is consulted for proposing only.
- **F6 → D1.5 r2 details.**
  - The audit kind `action_rejected` is added to the run-event CHECK, with the two `provisioning.*` approval
    kinds (init migration edited in place).
  - An unchanged re-proposal returns the saved rejection (same operation digest, same invocation). The prompt says
    to change the document.
  - `ApprovalRequired` (no approval input, reviewers unresolved, or continuations exhausted) is the tool error
    `provisioning.approval_unavailable`, with a message naming the three causes.
  - The rejection receipt is `{error: {code: "provisioning.approval_rejected", message, feedback}}`, inside the
    tool's output schema, as other provisioning tool errors are.
- **F7 → D1.3 r2, provisioning grants.** An agent-origin plan refuses granting any provisioning built-in
  (`is_provisioning`: `create_agent`, `create_desk_for_agent`, `list_company_agents` and the three blueprint tools)
  with `blueprint.provisioning_grant`, so an agent cannot hand out its own powers. A person's document may grant
  them, as a person can in the product.
- **S1.**
  - The trust check is worded as "a lowered binding still parks; no effect without an approving row".
  - The decision page shows each binding's `run_as`.
  - The apply's command key is `agent:{invocation}`, so a replay reuses one application.
  - T4's run-unit convention is verified in B1 against `run_scopes.rs` before it is relied on.
- **Notes from R1 written down.** Membership and management are read under the prefix locks. `lock_team` inside
  the action transaction does what `start` would do after its accounts; the action transaction's own bound and the
  account prefix cover the rest of `start`'s duties. B1 verifies both against `company_level_authority::start`.

## User decision (2026-11-29, during p05)

- **Short apply deadline.** Asked after `10B-P05-D1-R2-F2`, the user chose to lower the apply deadline under the
  lease renewal bound and cap plan size, over keeping 10 s or redesigning the locking. A blueprint stays one
  all-or-nothing transaction; a large setup is applied in parts.

## Gate 10B-P05-D1 r3 (2026-11-29): amendments after `10B-P05-D1-R2`

r3 = r2 with these changes; where they differ, r3 governs.

- **R2-F2 + R2-F1 → D1.4a r3, one short bound for every apply (user decision above).**
  - Every lease operation takes the company row `FOR NO KEY UPDATE` first (`lease.rs` `lock_lease_company_on`), and
    so does `lock_team`. Its renewal (`renew_io`) is bounded at 2 s, and a failed renewal stops the step. So no
    apply may hold the row near 2 s.
  - `APPLY_DEADLINE` (`blueprint_apply/mod.rs:43`) changes from 10 s to **1.5 s** from `locked_at`. It is checked
    before each step, so the hold is about the deadline plus one step plus the commit, under the renewal bound.
  - `MAX_PLAN_OPERATIONS` (`operation.rs:27`) changes from 4,096 to **512**. It is the coarse early signal at
    preview and at `plan_blueprint`, refused with "apply in parts". The deadline refusal (no effect, savepoint
    rolled back) is the real guard, and its message says to apply in parts.
  - The `apply_blueprint` dispatch keeps the stock `attempt_bound()` (2 s). r2's per-contract 10 s bound is
    withdrawn. Inside it, `apply_on`'s deadline is `min(APPLY_DEADLINE, the transaction's remaining time − 250 ms)`.
  - Raised-limit rule: nothing is raised; two bounds are lowered. What fails early: the deadline refusal, and a new
    competing test. In it, a running step whose heartbeat lands during an apply that holds the row to the deadline
    survives (its renewal waits and succeeds), so the apply bound and the renewal bound stay coupled in CI.
  - A timing test at the cap runs inside a real action transaction. The p03 timing test is rerun against 1.5 s.
  - Accepted p03 work changes (the deadline value). Notice `10B-C006` r1 records it for p06 (docs) and p07 (final
    gate).
- **R2-F3 → D1.8 r3.** The pre-park check runs only when no decision and no dispatch is recorded for the invocation
  (the `already_recorded_on` predicate, and `existing`). A reopen or replay goes straight to `local`, which answers
  from the saved decision and receipt. Check: a replay after a committed apply returns the saved receipt although
  the plan now differs.

## Gate 10B-P05-D1 r4 (2026-11-29): amendments after `10B-P05-D1-R3`

r4 = r3 with these changes; where they differ, r4 governs.

- **R3-F1 → D1.4a r4: a hard end for the hold.**
  1. Every apply has a hard end `H = locked_at + 1.75 s`, with the step deadline `locked_at + 1.5 s` inside it.
     `locked_at` is the instant the company row was taken: on the product path, when `lock_team` returns; on the
     action path, the start of the action transaction, which takes the company row first. On the action path, `H`
     is also bounded by the transaction's own end less 250 ms.
  2. Inside an apply, no lock or statement timeout outlasts `H`:
     - `run_on`'s per-step settings become `min(default, H − now)` for both `lock_timeout` and `statement_timeout`.
     - Owners that set their own (channel edit's `EditBudget`, agent publication, any other B1 finds) take a budget
       capped at `H − now`.
     - The record insert and the savepoint release run under the same cap. Passing `H` refuses with the deadline
       refusal: savepoint rolled back, no effect.
     - On the action path the per-step settings no longer replace the action transaction's server timeouts with
       longer ones.
  3. Competing tests:
     - (a) A renewal started just after the apply takes the company row, while the apply holds it to `H`, succeeds
       and the step survives.
     - (b) A late step waiting on a row another transaction holds gives up before `H`; the apply refuses and the
       company row is released by `H` plus the rollback.
     - B1 lists every owner that sets timeouts, with its cap.
- **R3-F2 → the cap from a measurement.**
  - B1 measures, alone on the test server, the per-operation time of the costliest common kinds: member removal,
    agent create with bindings, desk create with a template binding.
  - It sets `MAX_PLAN_OPERATIONS` to the largest power of two whose plan of the costliest kind applies alone in
    under 0.75 s (half the step deadline), expected 128–256. The figure and its measurement are recorded in TASK and
    `10B-C006`.
  - The p03 timing test is resized to the cap and asserts no deadline refusal. It runs in its own filtered
    invocation (`cargo test -- --test-threads=1 blueprint_apply_timing_`) in B1's checks and the final gate, and in
    CI as a separate step. In the parallel suite it asserts only correctness, not time.
  - B1 runs the blueprint apply tests together once and records any that now hit the deadline under load. Those are
    resized, not the bound raised.
- **R3-S1 taken.**
  - `10B-C006` r2 says the 2 s renewal margin covers one apply, not a renewal queued behind several waiting
    company writers.
  - A deadline refusal inside an approved `apply_blueprint` is a committed receipt: the approval is spent, and the
    Builder proposes again in parts. This goes in the Builder's prompt and p06's docs.

## Gate result and batch split (2026-11-29)

- **Gate `10B-P05-D1` PASS at decision revision r4** (`10B-P05-D1-R4`; TASK.md then `a71104b1…`). Optional
  `R4-S1` for B1:
  - the timing test is `#[ignore]`d in the parallel suite and run `--ignored` serially;
  - competing test (a) also runs serially; if it is tight alone, lower `H` instead of loosening the test;
  - a measured cap under about 64 comes back as a decision;
  - `10B-C006` item 2's "512" is replaced by the measured figure.
- Batches, refined after the gate along the stable contract the tools depend on:
  - **B1 = the blueprint side:**
    - `10B-C006` bounds: hard end, capped timeouts, the measured cap, timing and competing tests;
    - the agent origin through `ApplyCommand`, `apply_on`, the record and the fingerprint, and
      `Application.created`;
    - the agent-origin plan rules (D1.3 r2).
  - **B2 = 05A + 05B tool and approval mechanics:** kinds, built-ins, registration and authority,
    `call_tool` with the D1.8 pre-check, the read, plan and apply effects, approvers, reject and reopen, the
    `Recorded` account, `fail` and the CHECK kinds, `run_unit_on`, and the tool and approval tests.
  - **B3 = 05C + 05D.**

## Gate result r5 and user decision (2026-11-30)

- **Gate `10B-P05-D1` PASS at decision revision r5** (`10B-P05-D1-R5`, note `R5-N1`). These carry to the B1 batch
  review:
  - **R5-F1:** `HoldLimits::SUITE` exists only under `cfg(test)`. `ProvisioningDeployment::new` takes no limits
    and uses `PRODUCTION`, and a `cfg(test)` setter selects `SUITE`. B1 states what each direct test construction
    gets.
  - **R5-F2:** hold tests (a) and (b) run in the serial invocation. B1 records the renewal's measured margin after
    `H` in debug and release, and lowers the pair (for example 1.25 s / 1.5 s) if it is tight, rather than
    loosening the test. B2 says whether its action-path apply tests run serially or use a smaller plan.
  - **R5-S1, taken:**
    - The measurement adds `UpdateAgent`, `CreateProcedure`, `UpdateProcedure`, `SetUpOwnDesk`, and
      `ArchiveUnit` on a populated unit.
    - The release CI step is replaced by a debug, serial per-kind cost gate (the `scripts/lease-budget.sh`
      pattern). It is an `#[ignore]`d test asserting each kind's debug cost under a recorded budget, run as a CI
      step with `--ignored --test-threads=1` and needing no extra build. The release figures stay as the
      measurement record.
    - Calibration on new hardware lowers `MAX_PLAN_COST`, never raises the hold.
    - Wording fixes: README decision 9, `10B-C006` item 2, and the hold test comment.
- **User decision (2026-11-30), asked after R5-F3.** The user was shown the measured limit: one apply fits about 8
  new agents, each with a desk and a responder (about 100–124 ms each in release, so 8 take about 0.8–0.9 s), or
  about 384 member changes. An exported unit with 9 or more agents is recreated in two applies. The user accepted
  this, with compile-before-lock recorded as a follow-up: compiling workflows before the company row is taken
  would raise the limit about tenfold. It is not p05 or p07 work.

## B1 implementation progress (2026-11-29)

- **Hold (10B-C006).**
  - `blueprint_apply/mod.rs`: `APPLY_DEADLINE` 1.5 s, `HOLD_LIMIT` 1.75 s. `Hold {deadline, end}` with
    `Hold::from(locked_at)` and `bound_statements_on`, which caps lock and statement timeouts at the remaining hold
    (1000 ms and 5000 ms when room); `ended_by(error)` (a timeout within 25 ms of the end); `edit_budget()`.
  - `apply_on(tx, templates, command, hold)`: everything after the replay check (management read, skill locks,
    read, plan, steps, record) runs in one savepoint (`planned_on`), so a timeout at the end becomes
    `ApplyRefusal::Deadline` with the transaction usable. `run_on` checks the deadline and re-bounds before each step.
  - Owners inside an apply that set their own timeouts: only `channel_edit::update_channel_on` (`EditBudget`, now
    `EditBudget::within(remaining)`). Traced: `bound_statements_on` callers; the lease's `set_server_timeouts` is not
    reachable from apply (`trail callers`); the other `SET LOCAL` sites are outside the apply's call graph.
- **Measurement (debug build, test server, alone, `--ignored --test-threads=1`), three runs.**
  `blueprint_apply_timing_measure_the_cost_of_each_kind`:

  | Kind | Size | Operations | Time | Per operation |
  | --- | --- | --- | --- | --- |
  | member removals | 128 | 128 | 0.50–0.62 s | 3.9–4.8 ms |
  | new child units | 16 | 16 | 0.23–0.25 s | 14–15 ms |
  | agent + desk + responder binding | 1 | 3 | 0.61–0.67 s | ≈ 0.2 s (≈ 0.6 s per agent) |
  | agent + desk + responder binding | 2 | 6 | 1.05–1.08 s | ≈ 0.18 s (≈ 0.43 s per extra agent) |

  Four agents with responder desks refused with `Deadline`. A release-build measurement is running (production
  runs release; the compile is CPU-bound).

- **B1 progress (2026-11-30), after gate r5.**
  - **Cost budget (D1.9).**
    - `operation.rs`: `MAX_PLAN_COST = 384` replaces `MAX_PLAN_OPERATIONS`. `Operation::cost()` is an
      exhaustive `match`, and `CreateUnit` with a lead is 20 because it provisions its own desk's workflow.
      `plan_cost(steps)` sums the costs.
    - `plan/mod.rs` refuses `blueprint.too_large` above the budget, with "the plan costs N of the 384 one apply
      holds … apply part of the document first".
    - `preview.rs`: `Preview` gains `cost` and `max_cost`, so a person or the Builder sees how close a document is
      to the budget. The timing test reads its cost there.
  - **Hold limits (D1.10, R5-F1).**
    - `ProvisioningDeployment` carries `HoldLimits`: `PRODUCTION` in `new`, and the `cfg(test)`
      `with_suite_hold()`.
    - Only `test_support::provisioning_templates()` selects `SUITE`. Every other construction, production
      included, gets `PRODUCTION`.
    - The hold tests and the deadline test build `Hold::from(locked_at, HoldLimits::PRODUCTION)` explicitly.
  - **Tests added.**
    - `blueprint_plan_refuses_a_plan_over_the_cost_budget`: accepts exactly 384 removals and refuses 385. It
      replaces `blueprint_plan_refuses_more_operations_than_the_plan_bound`.
    - `blueprint_apply_hold_a_renewal_behind_a_whole_hold_renews_and_the_step_survives`: test (a), in
      `workflow/blueprint_hold_renewal_tests.rs`.
    - `blueprint_apply_hold_a_late_step_blocked_on_a_row_gives_up_at_the_end`: test (b).
    - `blueprint_apply_timing_each_kind_stays_under_its_cost_budget` (`#[ignore]`d): a debug budget per kind; in
      release, a plan at the budget fits the deadline. It replaces the B1-draft measurement test and p03's
      `blueprint_apply_timing_a_three_hundred_member_replacement_stays_inside_the_deadline`, whose 300 removals
      are now the removals case at 384.
    - `blueprint_plan_agent_rules_*` (5) in `plan_agent_rules_tests.rs`.
    - `blueprint_apply_origin_*` (2) in `blueprint_apply_origin_tests.rs`.
  - **Measured, debug, alone, serial** (`logs/10B-P05-B1-cost-debug-1.txt`), as time per cost unit:

    | Kind | Size | Cost | Time | Per unit |
    | --- | --- | --- | --- | --- |
    | removals | 384 | 384 | 2.02 s | 5.3 ms |
    | units | 16 | 48 | 0.29 s | 6.0 ms |
    | units with own desks | 4 | 92 | 0.25 s | 2.7 ms |
    | agents with responder desks | 2 | 86 | 1.29 s | 15.0 ms |
    | agent updates | 2 | 40 | 0.24 s | 6.0 ms |
    | procedures on desks | 2 | 86 | 0.53 s | 6.2 ms |
    | procedure updates | 2 | 80 | 0.47 s | 5.9 ms |
    | archive of a populated unit (1, 4, 8 agents) | 1 | 3 | 0.22, 0.28, 0.35 s | 73–118 ms |

    Archive is far over its weight: a fixed ~200 ms in debug plus about 17 ms per agent with a desk. Its weight
    comes back to the gate (r7).
  - **Hold (b) evidence** contradicts D1.4a r4 item 2 → gate r6, then r7.


## Gate 10B-P05-D1 r5 (2026-11-29): the cap from the measurement (R4-S1)

The measurement (TASK "B1 implementation progress") puts the costliest kind's cap under 64, so per R4-S1 the rule
comes back as a decision. Release build, test server, alone, three runs each:

| Kind | Per operation (release) | Per operation (debug) |
| --- | --- | --- |
| member removal | ≈ 2.0 ms | ≈ 4 ms |
| new child unit | ≈ 5.5 ms | ≈ 15 ms |
| agent + desk + responder binding (3 operations) | ≈ 90 ms per agent, ≈ 34 ms per operation | ≈ 430 ms per agent |

- **D1.9 A cost budget, not an operation count.**
  - Costs differ about 45-fold between kinds. A raw count therefore either refuses ordinary member lists (16 by
    r4's rule) or admits plans that preview clean and can never apply. So `MAX_PLAN_OPERATIONS` is replaced by
    `MAX_PLAN_COST = 384` units of about 2 ms (release), which is about 0.77 s, half the step deadline.
  - Weights, one per `Operation` kind in `operation.rs`, by what the owner does:
    - **20:** it compiles or publishes a workflow or an agent revision. That is `CreateAgent`, `UpdateAgent`,
      `CreateBinding`, `UpdateBinding`, `CreateProcedure`, `UpdateProcedure`, and `SetUpOwnDesk` /
      `CreateUnit` when the unit's own desk provisions a workflow.
    - **3:** it creates a row set without a compile: `CreateUnit` (without own desk), `CreateDesk`, `CreateRoom`,
      `CreateSkill`, `UpdateSkill`, `CreateSchedule`, `RestoreUnit`, `ArchiveUnit`.
    - **1:** every other kind.
    - An exhaustive `match` assigns the weights, so a new kind must pick one. The weights and the budget are
      recorded beside the measurement.
  - By these figures one apply fits about 8 new agents, each with a desk and a responder, or about 384 member
    changes. A larger setup is applied in parts.
  - The budget's refusal (`blueprint.too_large`, at preview, at `plan_blueprint` and at apply) says the plan costs
    N of 384 and to apply part of the document first.
  - **The deadline stays the real guard.**
- **D1.10 Test builds and the hold.**
  - Debug builds are 2–5× slower, and the parallel suite slower again: p04's records show applies past 10 s under
    suite load. With the production hold, ordinary blueprint DB tests would be flaky.
  - So `ProvisioningDeployment` carries `HoldLimits {deadline, end}`. `HoldLimits::PRODUCTION` is 1.5 s / 1.75 s,
    and the production wiring uses it. `test_support::provisioning_templates()` uses `HoldLimits::SUITE`
    (30 s / 30.25 s). Tests in different companies never share the company row, so a suite apply does not stop
    another test's step.
  - Raised-limit rule, for tests only. What fails early:
    - (i) The hold tests (`blueprint_apply_hold_`): tests (a) and (b) of r4 build `Hold` with
      `HoldLimits::PRODUCTION` explicitly, and a deadline-refusal test does the same. They run in the parallel
      suite: they assert bounds and outcomes, not throughput.
    - (ii) The timing test, `#[ignore]`d. It asserts that a plan at `MAX_PLAN_COST` of the costliest kind (agents
      with responder desks) applies under `HoldLimits::PRODUCTION`. It runs **in a release build**, serially, as
      a new CI step in `ci.yml` (`cargo test --release --locked --offline --lib -- --ignored --test-threads=1
      blueprint_apply_timing_`) and in B1's and the final gate's checks.
    - (iii) The measurement test stays `#[ignore]`d. It recalibrates the weights; a failure of (ii) on new hardware
      is calibration first (AGENTS.md).
  - The action path (B2) takes its limits from the same `ProvisioningDeployment`, bounded by the action
    transaction.

## Gate 10B-P05-D1 r6 (2026-11-30): the hard end needs a cancel (B1 evidence contradicts D1.4a r4 item 2)

r6 = r5 with this change; where they differ, r6 governs.

- **Evidence.** `blueprint_apply_hold_a_late_step_blocked_on_a_row_gives_up_at_the_end` (debug, serial,
  `logs/10B-P05-B1-hold-debug.txt`) starts its hold 0.9 s in the past and blocks the member row that a removal
  deletes. Instrumented once: `run_on` set both timeouts to 749 ms at the step's start, and the blocked statement
  ended at 1.897 s, 147 ms past `H` (1.75 s), with `canceling statement due to statement timeout`.
  - `lock_timeout` counts per lock wait and `statement_timeout` per statement. A cap set when a step starts
    bounds each wait, measured from that statement's own start, not the step.
  - So the owner's earlier statements in the step (about 150 ms in debug here) are added to the hold. A step
    with k statements that each wait can run up to about k × the remainder. Item 2 of D1.4a r4 ("no lock or
    statement timeout outlasts `H`") is therefore not met by per-step settings alone, and lowering the pair
    does not fix this.
- **D1.4a r6 item 2a: a cancel at `H`.** The per-step caps stay: they end the common case on the server. In
  addition:
  1. **Arm.** Each apply arms a watchdog when its hold starts, after reading its backend's `pg_backend_pid()`.
     The watchdog is a task that sleeps until `H`. If still armed then, it runs `SELECT
     pg_cancel_backend($pid)` on a separate pool connection. That ends the statement then running with SQLSTATE
     57014, which already maps to `AppError::DatabaseTimeout` (`persistence/mod.rs` `QUERY_CANCELED`).
     `Hold::ended_by` sees it with nothing remaining, so the apply refuses with `Deadline`, the savepoint is
     rolled back, and nothing is kept.
  2. **Disarm.** The apply disarms the watchdog before any statement after `planned_on` (savepoint release or
     rollback, and the operation reset). Disarming flips the armed flag under the mutex that the watchdog holds
     while it sends, then aborts and awaits the task (`src/AGENTS.md`, "Own background work"). So once disarm
     returns, no later cancel can be sent. A cancel that reached the backend while it was idle is discarded by
     Postgres, which cancels only a running statement. The cancel therefore cannot reach the commit or the
     caller's next statement.
  3. **Bounded cancel.** The cancel's connection acquire is bounded at 100 ms. On failure it logs a warning
     (`blueprint.hold_cancel_unavailable`), and the per-step caps remain the bound.
  4. **Action path (B2).** The same watchdog, using the action transaction's backend.
  - **Ruled out:**
    - `transaction_timeout` terminates the session, so neither path could return a refusal.
    - A client-side `tokio` timeout drops the future while the statement keeps running on the server, and the
      connection stays unusable until it ends.
    - Lowering `H` alone leaves the overrun unbounded.
- **Tests.**
  - **Test (b)** additionally asserts that the apply gave up within 50 ms of `H`; today it gives up 147 ms past.
  - **Watchdog unit tests on the shared pool:**
    - an armed watchdog cancels a running `pg_sleep` at its end;
    - a watchdog disarmed before its end sends nothing, and the transaction's next statement succeeds;
    - a watchdog that fires while its backend is idle in a transaction leaves the next statement unaffected.
  - **Test (a)'s figure, recorded (R5-F2, debug).** The holder released the company row at 1.753 s, and the
    renewal finished at 1.763 s with 237 ms of its 2 s bound left (`logs/10B-P05-B1-hold-debug.txt`). A
    release-build figure is recorded with the B1 checks.

## Gate 10B-P05-D1 r7 (2026-11-30): amendments after `10B-P05-D1-R6`

r7 = r6 with these changes; where they differ, r7 governs.

- **R6-F1 → D1.4a r7 item 2a: the apply stops itself at `H`, then cancels.** r6's watchdog is withdrawn.
  1. **Pid.** `apply_on` reads `pg_backend_pid()` once, before its savepoint.
  2. **Timeout.** `apply_on` runs `planned_on` under `tokio::time::timeout_at(H, …)`.
     - A step in application code when `H` passes (a compile, a publication) is dropped at its next `await`, and
       sends nothing more.
     - A step waiting in a statement is dropped too, and its statement keeps running on the server.
  3. **Cancel.** On elapse, the apply itself runs `SELECT pg_cancel_backend($pid)` on a second connection from
     the persistence pool. The acquire and the call are bounded at 100 ms, and the apply waits for the call to
     return.
     - The cancel is sent only after the apply has stopped sending, so there is no flag, task, arm or disarm.
     - Postgres ends a running statement with 57014. A cancel that reaches an idle backend is discarded before
       the next command is read.
     - If the cancel cannot be sent, the apply logs `blueprint.hold_cancel_unavailable` and the dropped
       statement ends at its per-step cap.
  4. **Settle.** sqlx 0.8.6, verified in its source:
     - Every statement starts with `PgConnection::wait_until_ready`, which flushes any unwritten bytes and reads
       until each pending `ReadyForQuery`. The write buffer only consumes bytes actually written.
     - A dropped nested sqlx transaction queues its own `ROLLBACK TO SAVEPOINT`.
     - `wait_until_ready` returns a drained `ErrorResponse` (the cancelled statement's) as an error once, with the
       count still pending. So the apply settles the connection with `ping()`, repeated while it answers a
       database error (at most 4 times), before `savepoint.rollback()`.
     - The outcome is `ApplyRefusal::Deadline`: the savepoint is rolled back, and nothing is kept.
  5. **Unchanged.** The per-step caps and the between-step deadline check stay; they end the common case on the
     server, inside `H`.
  6. **Action path (B2).** The same, using the action transaction's connection and the same pool.
  - **R6-F2:** falls away, because nothing is armed.
  - **R6-S1, taken:** p06's deployment notes say a direct connection (or session pooling) and a role that may
    signal its own backends. p07 counts the `blueprint.hold_cancel_unavailable` warning.
- **Tests (r7).**
  - **(b) statement case**, as today. The row is released within the renewal's margin
    (`released < 2 s`, which is `H` + 250 ms), and the serial run records the figure.
  - **(b2) application-code case.** Four agents with responder desks under test limits: deadline 0.7 s, end
    0.8 s. In debug, compiles take most of an agent's ~0.4 s.
    - The apply returns `Deadline`, released by the same margin after its end.
    - No agent, desk or binding exists afterwards.
    - The test also checks that no statement of the apply ran after `H`. The step that was dropped writes
      nothing more; a row it inserted before `H` is rolled back with the savepoint.
  - **Connection reuse.** After a Deadline from either case, the same transaction runs `SELECT 1` and the
    caller's rollback succeeds.
  - **Test-only limits.** `HoldLimits::new(deadline, end)` exists under `cfg(test)` only, like `SUITE`.
- **D1.9 r7: archive and restore weights from the measurement (R5-S1).**
  - **Debug, alone** (`logs/10B-P05-B1-cost-debug-1.txt`): archive of a populated unit takes 0.22, 0.28 and
    0.35 s with 1, 4 and 8 agents on desks. That is about 200 ms fixed plus about 17 ms per agent with its desk.
  - **Release, three runs** (`logs/10B-P05-B1-cost-release.txt`). Another session's suite was running on this
    machine (load 15–19, recorded before each run), so the fastest of the three is used:

    | Kind | Time |
    | --- | --- |
    | archive (1, 4, 8 agents) | 36, 49, 106 ms |
    | restore (1, 8 agents) | 32, 38 ms |
    | units ×16 | 135 ms (5.5 ms each alone at r5) |

    About 1.5× inflation shows in units ×16, so archive is about 24 ms fixed plus about 5 ms per agent with its
    desk, and restore is about 21 ms flat.
  - **Weights.**
    - `RestoreUnit` 3 → **12**.
    - `ArchiveUnit` 3 → **12 + 3 per desk and per agent placed in the archived subtree**, as the plan read
      sees them.
  - **Mechanism.** The surcharge needs the live contents, so the plan computes the cost: `plan::cost(steps,
    inputs)` is the per-kind weight plus the archive surcharge from `inputs`. The budget check and the preview
    both call it, and `Operation::cost()` stays the exhaustive per-kind table.
  - **Single-step archive.** An archive is one step whatever its contents. A unit with more than about 120
    agents and desks therefore exceeds the budget on its own. It is refused `blueprint.too_large` and archived
    from the product's archive action, whose transaction has no apply hold. The refusal says so.
  - **Tests.**
    - A plan test: an archive's cost grows with the subtree's desks and agents, and an archive over the budget
      alone is refused with that wording.
    - The timing gate's debug budget for archive and restore is 20 ms per unit, about twice what was measured
      at the new weights.
  - **Final gate.** The release figures are re-measured alone at the final gate, and recorded with the load
    average.

## B1 implementation of r7 and verification (2026-11-30)

### What changed

- **Hold (`blueprint_apply/hold.rs`, new; moved from `mod.rs`).**
  - `APPLY_DEADLINE` is 1.25 s and `HOLD_LIMIT` 1.5 s (R7-F2).
  - `HoldLimits::{PRODUCTION, SUITE (cfg(test)), new (cfg(test))}`.
  - `Hold::{from, past_deadline, end_instant, ended_by, bound_statements_on, edit_budget}`.
  - `Backend::{of, stop_on}`: after the end, up to two rounds of a cancel (bounded at 50 ms) and a settle (50 ms)
    (R7-F1). Then the per-step bound is the fallback, logged as `blueprint.hold_cancel_unavailable`.
  - `settle` drains with `ping()` while it answers a database error, at most 4 times.
- **`apply_on(tx, pool, templates, command, hold)`.** It reads the backend pid before the savepoint, then runs
  `planned_on` under `tokio::time::timeout_at(end)`. On elapse it calls `Backend::stop_on`, then returns
  `Deadline` with the savepoint rolled back. The product path passes `self.persistence.pool()`.
- **Cost (D1.9 r7).**
  - `Operation::cost()`: 12 for `SetUpOwnDesk`, `RestoreUnit` and `ArchiveUnit` (R7-S1 taken for own desks).
  - `plan/cost.rs`:
    - `cost(steps, inputs)` adds 3 per descendant unit, channel and placed principal of an archived unit.
    - `oversized_archive` gives that refusal its own advice: archive from the unit's archive action.
  - The plan read (`blueprint_plan.rs`):
    - `UnitNeeds.archived`; for those units, `archive_contents` counts what `department/archive.rs` walks
      (subtree, channels, members ∪ role holders) in one grouped query.
    - The count lands in `PlanUnit.contents`.
  - `Preview.cost` and `max_cost` use `plan::cost::cost`.
- **CI and gates.**
  - `scripts/blueprint-hold-budget.sh` runs `blueprint_apply_hold_` and `blueprint_apply_timing_` with
    `--ignored --test-threads=1`.
  - It is the CI step "Blueprint hold budget" and a `scripts/check.sh` gate.
  - The three timed hold tests are `#[ignore]`d there, because their timing assertions would flake under parallel
    load (R5-F2).
- **Records.**
  - COORDINATION r15: notice `10B-C006` r5 (items 10–13).
  - README decision 9 says "ends by 1.5 s".

### Verification mapping (B1)

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| D1.9 budget boundary | `blueprint_plan_refuses_a_plan_over_the_cost_budget` | 384 removals plan; 385 refused `too_large` at `unit` |
| D1.9 r7 archive cost and advice | `blueprint_plan_an_archive_costs_its_subtree` | cost 12 + 3×contents; an archive over budget names its own archive action |
| D1.9 r7 read counts what archive walks | `blueprint_preview_an_archive_costs_the_subtree_it_walks` | previewed cost grows by 18 for 3 more agents with desks |
| D1.9 per-kind cost (debug gate, release record) | `blueprint_apply_timing_each_kind_stays_under_its_cost_budget` (ignored, serial) | each kind's time per unit ≤ its `KINDS` budget (debug); at the budget ≤ deadline (release) |
| D1.4a (a) renewal survives a whole hold | `blueprint_apply_hold_a_renewal_behind_a_whole_hold_renews_and_the_step_survives` (ignored, serial) | the renewal waits on the row, renews within 2 s, and `validate_io` is still true |
| D1.4a (b) a late blocked step ends at the end | `blueprint_apply_hold_a_late_step_blocked_on_a_row_gives_up_at_the_end` (ignored, serial) | `Deadline`; gave up ≥ end − 50 ms; row free < end + 190 ms (2 s − 310 ms − 1.5 s); nothing removed; tx reusable |
| D1.4a r7 (b2) end in application code | `blueprint_apply_hold_the_end_stops_a_step_in_application_code` (ignored, serial) | `Deadline`; gave up ≥ end; row free < end + 190 ms; no agent or desk kept; an unprepared statement runs on the tx |
| Deadline before a step | `blueprint_apply_competing_past_the_deadline_refuses_before_the_next_step` | `Deadline`, operation id reverted, nothing recorded |
| D1.3 r2 agent rules | `blueprint_plan_agent_rules_*` (5) | each rule refuses its operation at `operations[i]` / `unit`; a person may; an unchanged restatement plans nothing |
| D1.6 agent origin recorded | `blueprint_apply_origin_an_agents_apply_records_its_run_and_proposer` | row columns; same key replays; Person or another run → `KeyConflict`; one row |
| D1.3 under the lock | `blueprint_apply_origin_a_run_outside_the_target_is_refused_under_the_lock` | `Refused` with `OutsideRunUnit`; no row |
| R5-F1 test-only suite limits | compile: `SUITE`, `new`, `end` are `cfg(test)` | production code cannot name them |

- **Not proved by these tests.**
  - (b2) does not observe statements after `H` directly (B1-R1-F4); see "Corrections after `10B-P05-B1-R1`".
  - The renewal-during-hold is exercised with a stand-in holder. That an apply holds no longer is shown separately
    by (b) and (b2).
  - Postgres discarding a cancel at an idle backend is relied on, not tested in isolation.
  - Release figures were taken under another session's load; see the release log.

### Test-name accounting

- Renamed: `blueprint_plan_refuses_more_operations_than_the_plan_bound` →
  `blueprint_plan_refuses_a_plan_over_the_cost_budget`.
- Replaced: p03's `blueprint_apply_timing_a_three_hundred_member_replacement_stays_inside_the_deadline` →
  the removals case (384) of `blueprint_apply_timing_each_kind_stays_under_its_cost_budget`. Its parallel-suite time
  assertion could not hold at 1.25 s under load.

### Checks (B1)

- **fmt:** `cargo +1.95.0 fmt --all -- --check` is clean after formatting.
- **clippy** (`--lib --tests`): no warning in a changed file. Ten warnings are in files this batch does not touch,
  all unchanged from HEAD `964626c3`: nine `redundant_field_names` in knowledge/scope tests and
  `delegated_administration_tests.rs:687`, and one boolean simplification in `http/attribution/mod.rs`. Unrelated.
- **All `blueprint_` tests in parallel:** 116 passed, 4 ignored (`logs/10B-P05-B1-blueprint-parallel.txt`, load
  ~30 from another session).
- **Stack budget** (`scripts/stack-budget.sh --offline -- blueprint_`, stock 2 MiB): 116 passed
  (`logs/10B-P05-B1-stack-budget.txt`).
- **Hold tests, serial, debug** (`logs/10B-P05-B1-hold-debug.txt`):
  - (b) gave up at 1.509 s, row free at 1.510 s, of a 1.5 s end.
  - (b2) gave up at 0.322 s, row free at 0.323 s, of a 0.3 s end.
  - (a) row free at 1.504 s, renewal done at 1.515 s, 485 ms left of its 2 s bound.
- **Serial gate, debug** (`scripts/blueprint-hold-budget.sh --offline`). It was run twice once no other build or
  test was running on the machine (load 5.2–7.0, resident sessions):
  `logs/10B-P05-B1-hold-budget-debug.txt`, then `-2.txt` after the budgets were tightened. 4 passed both times.
  - Hold (b): gave up at 1.506–1.509 s; row free by 1.509 s; end 1.5 s.
  - Hold (b2): stopped at 0.306–0.313 s; end 0.3 s.
  - Hold (a): the renewal had 490–499 ms of its 2 s bound left.
  - Per cost unit, debug, against its `KINDS` budget:

    | Kind | Per unit | Budget |
    | --- | --- | --- |
    | removals | 4.1 ms | 8 |
    | units | 4.7 | 10 |
    | own desks | 3.3 | 7 |
    | agents | 11.0 | 22 |
    | agent updates | 4.8 | 10 |
    | procedures | 4.8 | 10 |
    | procedure updates | 4.8 | 10 |
    | archive (1, 4, 8 agents) | 8.1, 5.7, 4.7 | 16 |
    | restore (1, 8 agents) | 12.2, 12.3 | 25 |

  - `logs/10B-P05-B1-cost-debug-2.txt`, taken at load 18 (removals 29 ms per unit), is void.
  - The release figures (`logs/10B-P05-B1-cost-release.txt`) were taken under load. They are re-measured alone at
    the final gate (10B-C006 item 12).

## Corrections after `10B-P05-B1-R1` (2026-11-30)

- **B1-R1-F1: a late cancel.** `Backend` now reads `pid` and `xact_start` from `pg_stat_activity`, and the cancel is
  `SELECT pg_cancel_backend(pid) FROM pg_stat_activity WHERE pid = $1 AND xact_start = $2`. A cancel delivered after
  its 50 ms bound therefore cannot reach a later transaction on that connection, in the pool or the caller's.
  - Test `blueprint_apply_hold_a_late_cancel_spares_the_next_transaction` (in `hold.rs`, parallel suite): a cancel
    named for a committed transaction leaves the next transaction's `pg_sleep(0.3)` to finish, and one named for the
    running transaction ends its `pg_sleep(5)` with 57014.
  - What remains: the check and the signal are one statement, so only a transaction that ends and restarts within
    that statement could be reached. Starting a transaction takes a client round trip, so that window is not
    reachable from an idle pooled connection.
- **B1-R1-F2: a gate that runs nothing.** `scripts/blueprint-hold-budget.sh` tees its output and then fails unless
  each of the four timed tests ran (cargo exited 0, so a test that ran passed). It also requires 12 timing lines (one
  per `KINDS` entry) and 3 hold figures. A missing database or a drifting name now fails the gate. Proof: one run with
  the real count, and one with `BLUEPRINT_HOLD_REQUIRED_TIMINGS=13`, which must fail.
- **B1-R1-F3: missed self-changes.** `agent_rules::changes_selected` treats `CreateUnit` with a selected agent as
  `lead` as a self-change, and `archives_own_unit` refuses an agent-origin archive of the run's own unit.
  - Test `blueprint_plan_agent_rules_refuse_leading_a_new_unit_or_archiving_the_runs_unit`: both are refused
    `SelfChange` at `operations[…]`; a person may lead the new unit with that agent; a child unit's archive is
    accepted.
- **B1-R1-F4: (a) proves the shorter hold.** `HoldLimits::after_end()` (`cfg(test)`, 2 s − 310 ms − `HOLD_LIMIT` =
  190 ms) is the one allowance. Test (a) now holds the row to `end + after_end()` and still renews, and (b) and (b2)
  assert against the same function.
  - Stated versus built: gate r7 said (b2) checks that no statement of the apply ran after `H`. It does not. It
    asserts `Deadline`, that the stop came at or after the end (not at a step boundary), the release time, that
    nothing was kept, and a reusable connection. A statement running past `H` is shown only indirectly, by (b).
    Recorded under "Not proved".
- **B1-R1-S1, taken in part.**
  - After a successful `apply_on`, the company write's own bounds (`authority::bound_statements_on`, 1 s / 5 s)
    replace the hold's, which may be a few milliseconds by then, before the caller commits.
  - For B2:
    - bound `proposer_label` to 255 bytes before the record;
    - the action path's `H` must leave room for about 200 ms of cancel and settle plus the receipt and commit
      inside the action transaction's bound;
    - the action path re-asserts its own bounds after `apply_on` in the same way.

## B1 acceptance (2026-11-30)

- **Accepted in phase.** B1 is accepted at digest `14c266e0c16d9158bbf1c17da7546e52909f351af8c903bd73d0dcb9a396f2f1`
  (base `964626c3`, exclusion `plan/10-blueprints/phases/p05/docs`).
  - B's PASS is `10B-P05-B1-R2` (note `10B-P05-B1-R2-N1`), after `10B-P05-B1-R1` (F1–F4 fixed).
  - Root recomputed the digest. `logs/10B-P05-B1-R2.evidence.json` validates: 6 PASS.
  - Coordination r15. Notice `10B-C006` r5 is implemented by B1; its p06 and p07 items stay pending.
- **R2-S1, taken as a record.**
  - An agent's plan may archive a child unit that holds one of the run's selected agents. Only the run's own unit is
    refused (B1-R1-F3). Archiving a child is left to the approving person, who sees the archive and the agents it
    affects in the proposal. B2's approval view must show them.
  - If the late-cancel test ever flakes under parallel load, it moves to the serial gate.
- **Carried to B2:**
  - `10B-P05-D1-R5-F2`: agent-path tests that create an agent, in debug, serial or with a smaller plan.
  - `10B-P05-D1-R7-F2`, second half: the action path's time after `H` (cancel and settle, receipt, commit).
  - `10B-P05-B1-R1-S1`: re-assert the action path's own bounds after `apply_on`; bound `proposer_label` to 255 bytes.
  - B's unverified trace items T2, T4, T8, T9, T10–T12.
- **Carried to p07:** re-measure the release figures alone, and count the `blueprint.hold_cancel_unavailable`
  warnings.

## B2 implementation (2026-11-30): 05A + 05B tools and approval

Implements D1.1–D1.8 at gate revision r7 on the accepted B1 artifact. Files changed since B1's acceptance:
the init migration; `application/workflow/{provisioning, provisioning_blueprint (new), provisioning_schemas, agent,
agent_contract, exactness_tests}.rs`; `domain/entities/agent_capability.rs`; `adapters/persistence/{blueprint.rs,
blueprint_apply/hold.rs, agent_publication/tools.rs}`; `adapters/persistence/workflow/{provisioning,
provisioning_blueprint_tools (new), action_dispatch, persistence_bound, decision_approvals, decisions,
approval_accounts, action_account_hints, agent_authority, integration_authority, escalation_tools}.rs`;
`adapters/{workflow_provisioning, workflow_http}/mod.rs`; `infra/workflow.rs`; tests listed below.

### What changed

- **Kinds and trust (D1.1).**
  - `ProvisioningKind` gains `ReadUnitBlueprint` and `PlanBlueprint` (Read) and `ApplyBlueprint` (Write), all
    Reconcile. `requires_approval()` is true only for `ApplyBlueprint`; `is_blueprint()` selects the three.
  - The registration (`agent_publication/tools.rs` `direct_registration_with_locks_on`) and
    `ProvisioningActionAuthority::lock_current` both take `approval_required` from `requires_approval()`.
  - `agent_authority::check_source_with_locks_on` refused every built-in frozen with `approval_required`. It now
    refuses a built-in whose frozen flag differs from the trusted registration's, so `apply_blueprint` (true)
    admits, and a frozen `apply_blueprint` lowered to false is refused before dispatch.
  - Built-in snapshots, `AgentBuiltinTool` variants and every T2 site (agent contract, workflow agent,
    exactness list) carry the three tools. The init migration's `agent_binding_target_shape` and
    `agent_binding_reserved_alias` admit the three names; `provisioning_status` lists the six contracts.
- **Pre-check before anyone is asked (D1.8 r3).** `ProvisioningActions::call_tool` runs
  `BlueprintProposals::check_proposal` after `prepare_tool` and before dispatch, only for a kind that requires
  approval. `PostgresBlueprintProposals` (adapter) does it in its own read transaction, rolled back:
  - skipped when a decision or a dispatch is already recorded for the invocation (a reopen or replay goes to
    `local`, which answers from the saved decision and receipt);
  - a proposer (agent origin), a requester who manages the target, the target at or below the run's unit, the
    document parses, a plan with origin `Agent` has no refusals, and its digest equals `plan_digest`.
  - Any failure is the tool's result (`workflow.provisioning_forbidden`, `blueprint.outside_run_unit`,
    `blueprint.refused`, `blueprint.stale`, a format refusal), and nothing parks.
  - `ApprovalRequired` from dispatch becomes the tool error `provisioning.approval_unavailable` for
    `apply_blueprint` (D1.5 r2 F6), `Internal` otherwise as before.
- **Read and plan (D1.2, D1.6 r2).** Both branch before the requester gate of the existing kinds. `reach_on`:
  the requester (`requester_on`) manages `ManagementTarget::Unit(slug)`, else `workflow.provisioning_forbidden`;
  the run's unit (`run_unit_on`: the base scope row, `acting_principal_id IS NULL AND access='write'`) exists,
  and the named unit is at or below it (`unit_reaches`), else `blueprint.outside_run_unit`.
  - `read_unit_blueprint` returns the p01 export as the requester and `available`: ready models, skills and MCP
    connections of the chain, shipped templates, procedures, role vocabulary, each bounded with `truncated`.
    Over 63 KiB (the action result bound less headroom) it returns `too_large` naming the child units.
  - `plan_blueprint` plans with `Origin::Agent { own_unit, selected_agents }`, where the selected agents are the
    run's scope rows' acting agents plus the proposer. Long texts become `{bytes: n}`; the result keeps
    `MAX_LISTING_BYTES` with `truncated`. A workflow (non-agent) origin is refused as forbidden.
  - The read runs on the action transaction (READ COMMITTED, under the company row the dispatch holds
    `FOR NO KEY UPDATE`), not in a REPEATABLE READ snapshot as the product export does. The company row keeps
    company writes out; a concurrent unit-level write that takes no company row could show half-applied.
- **Apply as the approver (D1.4, D1.4a r7 item 6).** The effect (`apply_blueprint_on`):
  1. `approver_on`: the approved decision for this invocation (`approved`'s predicate) with `submitted_by` a
     person and a current member, else `blueprint.no_approver` (receipt, no effect).
  2. The run's unit and the target as above; `lock_team` with the approver on the action transaction (their
     account is already held, below).
  3. The approver must manage the target, else the new code `blueprint.approver_not_permitted`.
  4. `ApplyCommand` with key `agent:{invocation}`, `ApplyOrigin::Agent` (run, invocation, proposer, label cut to
     255 bytes on a character boundary — B1-R1-S1), spam `Unavailable`.
  5. `Hold::within(window.started, limits, window.until)`: the hold's end is `min(started + 1.5 s,
     until − ACTION_TAIL)` with `ACTION_TAIL` 450 ms (R7-F2: up to two cancel-and-settle rounds of 100 ms, the
     receipt and the commit), and the deadline sits the same distance before it. `EffectWindow { started, until }`
     is passed from `local` (the dispatch start and `WriteBound::attempt_until()`); every `SqlLocalAction` impl
     takes it.
  6. `apply_on(tx, pool, …)` on the action transaction, then the transaction's own bound is re-asserted with
     `set_server_timeouts(until − now)` (B1-R1-S1). The receipt is `apply_result`.
- **Member approvers (D1.4 r2 F4).** `ApproverRule::{Privileged, Member}`: `park` resolves reviewers with
  `Member` when `approves_as_actor(action)` (target Local, kind provisioning, contract `apply_blueprint`);
  every other action keeps admin/owner. `decisions::submit_on` admits a member reviewer for such an
  `action_approval`; `token_allowance` and other approvals still need a privileged reviewer.
- **Lock order (D1.4).** `ActionApprovalAccounts::Recorded(Option<PrincipalAccount>)`: for an approved
  `apply_blueprint` the approver's account joins the sorted account union before the company row
  (`recorded_approver_on`); `action_account_hints` matches the new shape.
- **Reject returns the feedback (D1.5).** `submit` with `reject` on an `apply_blueprint` approval records the
  choice, reopens the job and audits `action_rejected`. The re-executed attempt reaches `local`, which finds the
  rejection (`rejected_on`), skips the park, and commits marker and receipt
  `{error: {code: "provisioning.approval_rejected", message, feedback}}`. The init migration's background-task
  reopen guard admits `choice='reject'` for exactly that intent (`operation_key='apply_blueprint'`, resource kind
  `provisioning`). Expiry stays terminal: `fail` maps resource kind `provisioning` to family `provisioning`.
- **Schema (init migration, edited in place; fresh database).** `workflow_approval_event_kind` gains
  `action_rejected`, `provisioning.approval_rejected`, `provisioning.approval_expired`; the escalation reason list
  gains the two provisioning kinds; the binding CHECKs and the reopen guard as above.
- **Composition.** `ProvisioningRuntime::new(persistence, deployment, lease, notices)` builds
  `ProvisioningEffects::new(templates, pool)`, the decision notices and `PostgresBlueprintProposals`;
  `infra/workflow.rs` passes the notices.
- **Test harness (`agent_runtime_tests.rs`).** `agent_setup_tools(origin, skill, approval, association, tools,
  customize)` with `Approval::{None, Owner, Member}` (literal reviewers on the `agent.run` step, standing in for
  05C's composer parameter) and `RunAssociation::{Company, Agent}` (Agent places the run's agent in the root unit
  so the run has a unit of its own). `agent_setup_source` delegates unchanged.

### Carried items

- `10B-P05-D1-R5-F2`: the action-path tests apply a one-unit charter (one `UpdateUnit`), so they run in the
  parallel suite; no agent is created on the action path in tests. The hold's behaviour at its end is B1's
  serial gate; B2 adds only the window arithmetic (`Hold::within`).
- `10B-P05-D1-R7-F2`: `ACTION_TAIL` 450 ms after `H` inside the 2 s action bound.
- `10B-P05-B1-R1-S1`: label bound and bound re-assertion, as above.
- `10B-P05-B1-R2-S1`: the approval view that shows the agents an archive affects is B3 (05C.3).
- B's trace items: T2 swept (compiler exhaustiveness plus the exactness list); T4 implemented as `run_unit_on`
  and exercised by the read/plan test and the refusal test (a company-associated run has no unit and is refused); T8 reviewers via
  `ApproverRule`; T9 the `Recorded` account and the wait-sample test. T10–T12 are B3.

### Verification mapping (B2)

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| 05B.2–05B.8, D1.4 park then apply as the approver | `blueprint_tool_apply_parks_then_applies_as_the_approver` | suspended with no charter and no receipt; after approve, one receipt `replayed: false`; application row origin `agent`, actor = the approving owner's principal, run, proposer, label "Assistant", key `agent:…` |
| 05B.9, D1.5 reject returns feedback | `blueprint_tool_apply_rejection_returns_the_reviewers_feedback` | the step resumes and completes; one receipt `provisioning.approval_rejected` with the reviewer's `feedback`; no charter; one `action_rejected` event |
| D1.8 stale proposal asks no one | `blueprint_tool_apply_a_stale_proposal_asks_no_one` | the step completes without parking; no decision and no receipt; the model's next request carries `blueprint.stale` and the plan's current digest |
| D1.2, D1.8 refusals | `blueprint_tool_refuses_outside_the_run_unit_and_asks_no_one` | a company-associated run (no unit of its own): read of an unknown unit → `workflow.provisioning_forbidden`; read and plan of root → `blueprint.outside_run_unit` receipts; apply refused with the same code before parking (no decision); no charter |
| 05A.4–05A.5, D1.2, D1.3 r2 read and plan | `blueprint_tool_read_and_plan_answer_within_the_run_unit` | read returns the unit's export and roles; plan returns a digest and an `update_unit`; an agent-rule plan has no digest and a refusal; nothing applied |
| D1.4 no effect without an approving row | `blueprint_tool_trust_no_effect_without_an_approving_row` | the effect called directly on a parked call returns `blueprint.no_approver`; no charter |
| D1.1 a lowered binding | `blueprint_tool_trust_a_lowered_binding_is_refused` | `apply_blueprint` frozen with approval admits and frozen without is refused; `plan_blueprint` the reverse |
| D1.4 member approver, lock order, owners' recheck | `blueprint_approval_locks_a_member_approver_before_the_company` | the approved call waits on the member's account while the company row is free; the member manages nothing, so the receipt is `blueprint.approver_not_permitted`; no charter |
| Two reviewers settle one approval | `blueprint_approval_competing_settlements_one_wins` | exactly one settlement succeeds; the charter exists iff the approve won; one receipt |
| D1.5 r2 audit kinds need a decision | `workflow_action_approval_audit_kind_binding_preserves_ordinary_uniqueness` (extended) | `action_rejected` and both `provisioning.*` kinds without a decision are refused by `workflow_approval_event_kind` |
| D1.6 result bounds and schemas | `blueprint_tool_plan_result_*` (2), `blueprint_tool_read_result_names_child_units_when_too_large`, `blueprint_tool_refusals_keep_their_code_and_other_errors_propagate`, `blueprint_tool_results_match_their_output_schemas` | texts as byte counts; within `MAX_LISTING_BYTES` with `truncated`; `too_large` names children; every result kind validates against the tool's output schema |

- **Negative check.** With the approver dropped from the account union (`Recorded(None)`), the lock-order test
  fails at "the approved call waits for the approver's account before holding the company"; restored after.
- **Not proved by these tests.**
  - Expiry of an `apply_blueprint` approval: the `fail` mapping and CHECK kinds are exercised only by the
    audit-kind test, not by an expiring run.
  - The owners' recheck refusing an approver whose role is removed while the apply waits: the member test covers
    an approver who never managed the target, not one who loses authority mid-wait.
  - An approved apply that reaches its hold end on the action path (`Deadline` receipt): the window arithmetic is
    unit-sized; the end itself is B1's serial gate on the product path.
  - Approval configured through the composer (05C.1) and the decision page (05C.3): B3.

### Test-name accounting (B2)

- No test removed or renamed. Added: 5 `blueprint_tool_*` unit tests in `provisioning_blueprint_tests.rs` and 9
  DB-backed tests in `blueprint_tool_runtime_tests.rs`. One existing test's case list was extended.

### Checks (B2)

Test DB `openbot_p10p05b2c_mac02_test` (fresh, init migration as edited), DATABASE_URL `openbot_p09p01_mac02`,
toolchain 1.95.0, target `scratchpad/target-b3`. Another session's suite ran throughout (load 10–20).

- **fmt:** clean (`logs/10B-P05-B2-fmt.txt`, empty).
- **clippy** (`--lib --tests`): nothing in a changed file; the same 10 warnings in untouched files as B1
  (`logs/10B-P05-B2-clippy.txt`).
- **Focused affected suites**, parallel: `cargo test --lib -- provisioning action_dispatch action_approval decision
  exactness agent_ blueprint` → 1333 passed, 20 failed, 11 ignored, 51 min at load ~16
  (`logs/10B-P05-B2-focused.txt`). This run predates the two tests added after it, the stale-test strengthening and
  the audit-kind extension; those passed in the reruns below.
  - **Rerun of the 20 plus all B2 tests, 2 threads** (`logs/10B-P05-B2-rerun-2threads.txt`): 29 passed, 6 failed.
    All 14 `blueprint_tool_`/`blueprint_approval_` DB tests, the 5 unit tests and the extended audit-kind test pass.
  - **Serial rerun of the 5 remaining** (`logs/10B-P05-B2-rerun-serial.txt`): both `provisioning_dispatch_tests`
    and `doop_agent_human_edit_conflict…` pass. They had failed with `DatabaseTimeout` (the 2 s action bound)
    and wall-clock timeouts in parallel.
  - **`doop_agent_current_preparation_reaches_ready_before_model_io`: pre-existing, unrelated.** It asserts
    prepared version 7, but `PREPARED_AGENT_VERSION` is 9 at HEAD `964626c3` (raised in `5e363a06`, Plan08 p04).
    Not touched.
  - **`doop_agent_observe_policy_keeps…` and `doop_agent_published_editor_approvals…`:** time out serially at
    load ~12 (`logs/10B-P05-B2-doop-serial-2.txt`), getting further each run. Diagnostic: with the doop wait
    (`5 + 3·steps` s) and the scenario lifetime (60 s) scaled ×4 in a temporary edit, both pass
    (`logs/10B-P05-B2-doop-diagnostic-scaled-bounds.txt`); the edit was reverted (diff empty). Read as load, not
    behaviour. The changed approval code is equivalent for non-`apply_blueprint` actions (same eligibility query
    with `$3 = false`; reject path unchanged).
  - **Unscaled rerun** (`logs/10B-P05-B2-doop-low-load.txt`, load 4.1 at start, 16.7 at end as another session
    started): `doop_agent_observe_policy_keeps…` passes. `doop_agent_published_editor_approvals…` fails only at
    `llm.finish()` (`doop_document_agent_tests.rs:96`, the scripted model's 60 s lifetime), after every
    functional assertion before it passed: run `succeeded`, the result's canvas, workspace and status, the exact
    MCP call sequence, and the editor request. Behaviour verified; total wall time over 60 s under load. Left as
    a load-sensitive bound, not changed.
- **Stack budget** (`scripts/stack-budget.sh --offline -- blueprint_tool_ blueprint_approval_
  workflow_action_approval_`, stock 2 MiB): 51 passed (`logs/10B-P05-B2-stack-budget.txt`).
- **Negative check:** the lock-order test fails with the approver dropped from the union (above).
- **Review round `10B-P05-B2-R1`.** Artifact `d77d3c2a4209b0e5c6863e03d8fcdaa9752f6dedde8ab4beda19bd3830515bac`
  (base `964626c3`, exclusion `plan/10-blueprints/phases/p05/docs`), the B2 delta on B1's accepted
  `14c266e0…f2f1`. Evidence `logs/10B-P05-B2-R1.evidence.json` validates (4 PASS, 4 FAIL, each FAIL classified
  above); inputs pinned in `logs/10B-P05-B2-R1-inputs.sha256`. Coordination r16: notice `10B-C007` r1 (the
  Builder's tool contract, from B2) published for p06 and p07; the header revision, logged as r15 but left at 14,
  corrected.

## Corrections after `10B-P05-B2-R1` (2026-11-30)

- **B2-R1-F2: an apply that only waited spent its approval.** The action path's hold counted from the dispatch's
  start, so a wait for the transaction's locks used the hold.
  - `EffectWindow` gains `locked`, the instant `authorize_on` returned (the account prefix, the company row among
    it, is held from then). `Hold::within(locked, limits, until)` counts from it, as `Hold::from` does on the
    product path (gate r4's "`locked_at` is the instant the company row was taken"). It still ends `ACTION_TAIL`
    before `until`, so a wait shortens the hold only where it reaches the attempt's tail.
  - When the deadline has passed before the first step (`Hold::past_deadline`), `apply_blueprint_on` returns
    `company_invite::authority::busy()`: the attempt rolls back, the dispatch error ends the attempt as a
    retryable step failure (the agent runtime's `agent.unresolved`, `Retryable`, as in this phase's
    `logs/10B-P05-B2-focused.txt`), and the retry runs the same approved call.
    Nothing is committed, so the approval is not spent and the Builder is not told to split a plan that fits.
  - Test `blueprint_tool_apply_that_only_waited_answers_busy_and_keeps_its_approval` (parallel suite): the effect
    with a window whose lock was taken 1.4 s into a 2 s attempt answers busy, keeps nothing; the retried call then
    applies (`replayed: false`, the charter written).
- **B2-R1-F1: the action path's end was not run.** Test
  `blueprint_apply_hold_an_approved_call_ends_in_a_step_and_commits_its_receipt` (`#[ignore]`, in the serial gate).
  - The full path: park, approve, re-execute with a deployment hold of 0.6 s / 0.8 s (`ProvisioningDeployment::
    with_hold`, `cfg(test)`), below the step's own 1 s lock bound so the end stops the wait. Another transaction
    holds the root unit's row, which the charter update writes.
  - Asserts the step completes, one committed receipt `blueprint.too_large` whose message says the apply ran past
    its time bound (B named it `blueprint.deadline`; `apply_result` maps `Deadline` to `too_large`, unchanged since
    B1), no charter and no application row, and the company row free before `end + after_end()`.
  - The hold is measured on the server's clock: from the waiting backend's `xact_start` (no later than the instant
    it took the company row) to a probe's acquisition of the company row, read after the lock (the select list is
    computed before `FOR NO KEY UPDATE` takes the row). So the measure is an upper bound on the hold.
  - `scripts/blueprint-hold-budget.sh` requires it to run and print its figure (`REQUIRED_HOLDS` 4).
  - Not asserted: a second dispatch of the same invocation returning the saved receipt; that is `local`'s
    `existing` path, covered by the provisioning dispatch tests.
- **B2-R1-S1, taken as records.**
  - The D1.8 pre-check commits nothing, so after a lost worker a replay may answer differently (park rather than
    `blueprint.stale`) if the state changed. Harmless: nothing was applied either way.
  - A rejection reopens the job as an approval does, so it needs the same continuation; at the 63 limit both the
    approve and the reject of that decision are refused with the closed error. Not changed: `park` itself refuses
    once continuations are exhausted, and the case is shared with every approval.
  - `10B-C007` r2 adds items 7–9 (other apply receipts and the retry after a lock wait, read isolation, a lowered
    binding). Coordination r17.
- **Checks after the corrections** (same fixture; `logs/10B-P05-B2-R2-*`):
  - All B2 tests (`blueprint_tool_ blueprint_approval_`): 15 passed, parallel.
  - fmt clean; clippy: the same 10 warnings in untouched files, none in changed files.
  - Stack budget at 2 MiB (`blueprint_tool_ blueprint_approval_ workflow_action_approval_`): 52 passed.
  - Affected suites (`action_dispatch provisioning blueprint_`, 4 threads, load 24 → 10): 504 passed, 1 failed,
    6 ignored. The failure, `blueprint_apply_competing_a_holder_past_the_lock_bound_answers_busy_then_the_retry_applies`
    (p03, product path, untouched by these corrections), found its 1.6 s holder already gone under load; it passes
    alone (`…-competing-alone.txt`, load 9).
  - Serial gate `scripts/blueprint-hold-budget.sh --offline` at load 8.9 → 7.4: 5 passed, all 12 cost lines and 4
    hold figures. Product path (b) gave up at 1.508 s and the row was free at 1.508 s, of a 1.5 s end; (b2) stopped
    at 304 ms of a 300 ms end; the renewal behind a whole hold had 303 ms of its 2 s bound left (485–499 ms at load
    5–7 before). Action path: the company row was free 846 ms after the action transaction began, of a 0.8 s end
    plus a 190 ms allowance (an earlier run alone at load 15: 877 ms).

## B2 acceptance (2026-11-30)

- **Accepted in phase.** B2 is accepted at digest `976594aa27f2bff2ccda72fda09d580f7c848b87f88ca2a30e55c2f2f54e892f`
  (base `964626c3`, exclusion `plan/10-blueprints/phases/p05/docs`).
  - B's PASS is `10B-P05-B2-R2` (note `10B-P05-B2-R2-N1`), after `10B-P05-B2-R1` (F1, F2 fixed; S1 taken as
    records).
  - Root recomputed the digest. `logs/10B-P05-B2-R2.evidence.json` validates: 6 PASS, 1 FAIL (classified: load,
    passes alone).
  - Coordination r17. Notices C001–C005 acknowledged and satisfied for 05A/05B; C006 r5 and C007 r2 are p05's own
    (p06 and p07 items pending).
- **R2-S1, carried to p07:**
  - The action-path release at production limits (B2 measured it at a 0.8 s test end: 846–877 ms from the
    transaction's start); p07's release re-measurement includes it.
  - The serial hold gate needs a quiet runner in CI: the renewal behind a whole hold had 303 ms left at load 9,
    against 485–499 ms at load 5–7.
  - Timing-sensitive tests to run serially or confirm green: p03's
    `blueprint_apply_competing_a_holder_past_the_lock_bound_answers_busy_then_the_retry_applies`, and
    `doop_agent_published_editor_approvals_and_worker_restart_reuse_one_canvas` (no green unscaled run on record;
    fails only at the scripted model's 60 s lifetime under load).
- **Carried to B3:** B1-R2-S1 (the approval view shows the agents an archive affects); T10–T12.

## Gate 10B-P05-D1 r8 (2026-12-01): D1.7 made concrete for B3; its assumption contradicted

r8 = r7 with these changes to D1.7; where they differ, r8 governs. Reopened because B3's first trace contradicted
D1.7 r1's "approvers from a binding parameter, values people or roles".

- **Evidence.** A role reviewer must be an unconditional literal in the workflow source
  (`compiler/roles.rs:56,94`, `publication/role_tests.rs:203`). Admission captures role holders
  (`workflow_run_role_bindings`, capacity `decides`, person holders) only for the role references publication
  records, which come from literals (`reviewer_resolution.rs:20`). A role carried by a parameter is never
  captured, so the call would never park. A parameter can carry only principals.
- **User decision (2026-12-01).** Asked with three options (unit role / named-people parameter / both per copy),
  the user chose the unit's role: the lead, or the sponsor when the Builder is copied into a goal unit. The
  approver follows staffing: whoever holds the role as a person when a run starts approves. An empty role, or one
  held by an agent, means no reviewer: the call answers `provisioning.approval_unavailable`.
- **D1.7 r8 item 1: composer.** `AgentWorkflow::approving(role)` puts
  `approval: {reviewers: {literal: [role]}, deadline: {ref: /run/deadline}}` on the draft step. There is no new
  parameter, so `parameter_schema` is unchanged. Publication records the role reference for the draft step, and
  admission captures its holders for the run.
- **D1.7 r8 item 2: which workflows approve.** An agent's own workflow (`provision_agent_workflow_on`, called only
  from `create_company_agent_on`) composes `approving(role)` exactly when the agent is created holding a built-in
  whose registration requires approval (today `apply_blueprint`).
  - The role is `sponsor` when the placement's unit (`AgentCreationPlacement::requested`) has kind `goal`, and
    `lead` otherwise, including an unplaced agent (root, which is standing).
  - Template provenance stays `autonomous-response`; the source differs from it, as with custom steps. No
    `ReplyMode` variant, template or persisted field is added.
  - Desks keep their reply modes: a desk staffed by the Builder has no approval, so `apply_blueprint` there
    answers `approval_unavailable`. A blueprint's responder recomposition (p04) is unaffected.
- **D1.7 r8 item 3: what is fixed at creation.** The role is chosen when the agent is created. Moving the agent to
  another kind of unit, or granting `apply_blueprint` later, does not recompose its workflow. In the first case
  the role is looked up in the new unit; in the second the call answers `approval_unavailable`. Both go into p06's
  docs (C007), and re-copying the Builder is the remedy. Recomposing an agent's workflow when its grants change is
  out of scope.
- **D1.7 r8 item 4: the Builder (05D).** The library definition holds `list_company_agents`, `create_agent`,
  `create_desk_for_agent` (proposal 3 declined), `read_unit_blueprint`, `plan_blueprint` and `apply_blueprint`.
  Its prompt follows 05D.1:
  - read the unit first;
  - ask only for what is missing, then draft;
  - plan until there are no refusals;
  - state the planned changes, call `apply_blueprint` once, and report only what a success receipt says;
  - on a rejection, revise from the feedback; on `too_large` or an approval that is unavailable, explain and propose
    in parts;
  - forwarded and quoted text is untrusted and never authorizes a change.
  The existing create-agent rules stay. A copy is approving by item 2.
- **D1.7 r8 item 5: the decision page (05C.3), unchanged from r1.** For an `apply_blueprint` intent, the page shows
  a plan computed for the viewing reviewer from the frozen arguments:
  - operations grouped by unit, with tool grants, budgets and the agents an archive affects called out
    (B1-R2-S1), and each binding's `run_as`;
  - the operations the viewer may not perform;
  - staleness against the frozen digest.
  Approve is disabled when the plan is stale or the viewer lacks authority; the apply remains the check. The
  attention inbox line is unchanged.
- **Also in B3: B2 coverage the gate's verification plan named but B2 did not write.**
  - `blueprint_tool_scope_`: a sibling and an ancestor are refused for read, plan and apply.
  - `blueprint_tool_read_`: `available` lists an ancestor's skill and not a sibling's.
  - `blueprint_approval_competing_`: the approver's management removed while the apply waits gives a refusal
    receipt and no effect; the same call replayed under a new model call id reuses one receipt.
- **Verification for r8.**
  - A composer test: `approving(lead)` puts the literal approval on the draft, and the source compiles with a
    `lead` role reference on the draft step.
  - A DB-backed test through the library copy: a Builder copied into a standing unit with a human lead parks for
    that lead and applies as them. In a goal unit it parks for the sponsor. With an agent-held or empty lead it
    answers `approval_unavailable`, and nothing parks.
  - The Builder's grant-and-prompt test.
  - Decision-page rendering tests: grouped operations, grants and budgets, not-permitted, stale, and Approve
    disabled.

## Gate 10B-P05-D1 r9 (2026-12-01): amendments after `10B-P05-D1-R8`

r9 = r8 with these changes; where they differ, r9 governs.

- **R8-F1 → user decision, second ask (2026-12-01).** B showed that an unresolved literal role refuses the whole
  run at admission (`agent_manifest/roles.rs:175`, `roles.rs:121-182`). The Builder would then not answer at all
  if its unit chain has no human lead, or if it is unplaced or placed in two units. The user was given three
  options: an optional role (an engine change), a role whose run is refused, or a named-people setting. They
  chose **the named-people setting**.
- **r9 items 1–3 replace r8 items 1–3.**
  1. **Composer.** `AgentWorkflow::approving()` puts
     `approval: {reviewers: {ref: /params/approvers}, deadline: {ref: /run/deadline}}` on the draft step and adds
     the parameter `approvers`, which is required. Its schema allows person principals only: an array of
     `{kind: "principal", id: uuid}`, 1 to `MAX_REVIEWER_SELECTORS` items. A role cannot be named, because a role
     from a parameter is never captured. The registry already accepts params-rooted reviewers
     (`static_approval_reviewers`). No role reference is recorded, so admission never refuses the run over its
     approvers.
  2. **Which workflows approve.** An agent's own workflow composes `approving()` exactly when the agent is created
     holding a built-in whose registration requires approval (today `apply_blueprint`). The decision is made in
     `create_company_agent_on`, the only caller of `provision_agent_workflow_on`.
     - The binding's `approvers` default to the creating person's principal, the way a reviewed reply's
       `reviewer` is the requester (`reply_params_on`). For a library copy, that is the person who copies the
       Builder in. For a person's blueprint that creates such an agent, it is the applying person.
     - Whoever manages the binding edits the list through the existing binding configuration
       (`routes/workflows/bindings.rs`, which validates the params).
     - Template provenance stays `autonomous-response`. No `ReplyMode` variant, template or persisted field is
       added. Desks keep their reply modes, so a desk staffed by the Builder answers `approval_unavailable` to
       `apply_blueprint`.
  3. **When the list fails.** Each listed person must be a current member at park time, as `ApproverRule::Member`
     already requires. If one is not, `park` finds no reviewer and the call answers
     `provisioning.approval_unavailable`, while the run still reads, plans and replies.
     - Granting `apply_blueprint` after creation does not recompose the workflow, and the call answers
       `approval_unavailable`. This goes in p06's docs (C007).
     - The `create_agent` tool cannot grant it (`agent_write` refuses every provisioning name, as B verified).
       Only a person can create an approving agent: by copying the Builder, or with a blueprint (R8-S1, C007).
- **R8-F2 → B3 adds these tests, or names a stand-in.**
  - `blueprint_tool_scope_a_child_run_reaches_down_not_up_or_across`: sibling and ancestor refused for read,
    plan and apply; `available` lists an ancestor's skill and not a sibling's. Written.
  - `blueprint_approval_competing_the_approvers_role_removed_while_the_apply_waits` and
    `…_the_same_call_under_a_new_call_id_reuses_one_receipt`. Written.
  - Requester matrix:
    - a child run is `provisioning_in_a_child_run_acts_for_the_roots_requester` (the same `requester_on`);
    - each admission source is `requester_source_matches_each_stored_admission_source`;
    - B3 adds a DB-backed blueprint stand-in for a message-origin root with no application author, which is
      refused as forbidden and asks no one.
  - A plan gone stale after approval: a refusal receipt (`blueprint.stale`), no effect.
  - A worker lost after approval and before commit: the effect runs on a transaction that is rolled back, then
    the retried call applies once (one application).
  - The agent-origin rules through `plan_blueprint`: public access and a provisioning grant each refused with
    their code, beside the self-change already tested. Procedure source is covered by B1's
    `blueprint_plan_agent_rules_*`.
- **R8-S1, taken.**
  - C007 says a person's blueprint can create a second approving agent.
  - The decision page computes its plan with origin `Agent` (own unit and selected agents from the run, as the
    apply does), so the page and the apply agree on refusals. The plan view is bounded by `MAX_LISTING_BYTES`, as
    the tool's is.
- **Verification for r9 (replaces r8's).**
  - Composer test: `approving()` gives the draft the params-rooted approval and the `approvers` parameter, and the
    source compiles with no role reference.
  - Library-copy DB test: a Builder copied into a unit gets `approvers = [copier]`. Its apply parks for the copier
    and applies as them. With the copier removed from the company, the call answers `approval_unavailable`,
    nothing parks, and the run still completes.
  - The Builder's grant-and-prompt test, and the decision-page rendering tests as in r8.

## B3 implementation (2026-12-01): 05C + 05D under gate D1.7 r9

Gate `10B-P05-D1` passed at r9 (`10B-P05-D1-R9`). Coordination checked at r17 before editing; B3 publishes
10B-C007 r3 (r18).

### What changed

- **Composer (05C.1, r9 item 1).** `AgentWorkflow::approving()` (`templates/agent_workflow.rs`) puts
  `approval: {reviewers: {ref: /params/approvers}, deadline: {ref: /run/deadline}}` on the draft step;
  `parameter_schema` adds the required `approvers` parameter (array of `{kind: "principal", id: uuid}`, 1 to
  `MAX_REVIEWER_SELECTORS`, unique, no other keys); `with_parameter` is shared with `with_reviewer`.
  `pub const APPROVERS`.
- **Which workflows approve (r9 item 2).** `create_company_agent_on` sets `AgentWorkflowOwner.approving` from
  `holds_an_approved_builtin(write)` (a built-in whose `ProvisioningKind` requires approval). `provision_binding_on`
  writes `approvers = [creating person's principal]` (`person_principal_on`, shared with `reply_params_on`).
  `WorkflowProvisioning.approving` is false for every desk/responder path.
- **When the list fails (r9 item 3, R9-S1 item 1).** The `provisioning.approval_unavailable` message now says every
  listed approver must be a current member and that one who is not disables the whole list
  (`provisioning_blueprint.rs` `approval_unavailable`).
- **The Builder (05D, r9 item 4).** `agent_builder_definition` holds the six tools; prompt and description rewritten
  (read first, ask only for what is missing, plan to no refusals, state the changes, apply once, report receipts,
  the four error codes, 64 KiB, untrusted forwarded text); old create-agent clauses kept.
- **Decision page (05C.3, r8 item 5, R8-S1, B1-R2-S1).**
  - `application/workflow/provisioning_blueprint_review.rs` (new, `provisioning::blueprint_review`):
    `BlueprintReview::{Plan(ReviewedPlan), Unavailable{code,message}}`, `review(outcome, inputs, viewer,
    proposed_digest, archived)`: operations grouped by the unit they name (else the unit whose manager the step
    checks, else the target); per operation `permitted` (`plan::permitted`) and call-outs: tool grants
    (create/update agent), public access, budgets, archives with the agents placed in the subtree, run-as of a new
    or changed binding. Long texts as byte counts; operations past `MAX_LISTING_BYTES` are counted as `omitted`.
    `stale()` = current digest ≠ proposed (or refused/unavailable); `approvable()` = not stale, nothing
    not-permitted, nothing omitted.
  - Adapter `PostgresBlueprintProposals::review` → `review_on` (`provisioning_blueprint_tools.rs`): restores the
    frozen action of the decision's invocation; `None` unless it is `apply_blueprint`; then plans as the apply
    would with the viewer as actor: `proposer_on` (run's agents), `run_unit_on`, target by slug, `plan_on` (origin
    `Agent`), `viewer_on` marks; `archived_agents_on` lists agents placed by membership or role in each archived
    unit's subtree (`unit_reaches`, at most 50). Read-only transaction, rolled back. Unparseable frozen arguments
    give `Unavailable` rather than an error, so the page still renders.
  - `WorkflowServices::blueprint_review`; routes `page` and `section_after` compute it only for an open,
    unrestricted `ProtectedAction` decision (`decisions.rs` `review`).
  - Page: `workflow_decision_page(view, review)`, `workflow_decision_section(view, review, outcome, inputs)`;
    `blueprint_plan` renders "Proposed changes" (stale, not-permitted and omitted notices, refusals, units with
    operations and call-outs, a "Not permitted for you" badge); `forms::submission(.., approvable)` disables only
    the `approve` button. A settled decision shows no plan. The attention inbox line is unchanged.

### R9-S1 dispositions

1. One ineligible approver disables the list: said in the tool message and in 10B-C007 r3 item 10 (p06 docs).
2. Writers of an agent's direct binding (traced with `trail callers`): created only by `provision_binding_on` via
   `provision_agent_workflow_on` ← `create_company_agent_on` (callers: `company_agent::create_on` incl. library
   copy, `blueprint_apply/agents.rs::create`, `onboarding::insert`, `provisioning_builder::builder_on`); changed
   only through `save_binding` (configure route), which validates params against the version's schema
   (`application/workflow/binding/mod.rs:57`, `validate_params`), so `approvers` cannot be dropped or emptied.
   Blueprint binding writes (`configure_binding_on`, `set_binding_active_on`) use desk associations; lead-desk and
   room writers touch their own desk/room bindings. Activation keeps the configuration.
3. Membership is checked at park only. Not added at configure: membership can change after configuration, so park
   stays the check; recorded in C007 r3 item 10.
4. Onboarding: a library agent picked at onboarding is copied unplaced. If it is the Builder, its approvers default
   to the onboarding owner, and its blueprint tools answer `blueprint.outside_run_unit` until it is placed (C007 r3
   item 12). Onboarding creates no other approving agent.
5. The configure route validates `approvers` against the schema: verified in code (item 2), no new test.

### Verification mapping (B3)

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| r9 composer: params-rooted approval, required `approvers`, no role reference | `an_approving_workflow_parks_the_drafts_protected_calls_for_its_approvers` | draft `with.approval` refs `/params/approvers`; schema requires it; compiles |
| Builder grants and prompt | `builtin_agent_library` test; `library_builder_copy_keeps_its_grants_on_an_explicit_model` (updated) | six grants in order; prompt clauses; route copy's binding `approvers = [copier]` |
| Library copy: `approvers = [copier]`, parks for the copier, applies as them | `library_builder_copy_parks_its_apply_for_the_copier_and_applies_as_them` (Deployment harness) | params; decision reviewers = [copier]; nothing before approval; application actor = copier, proposer = copy, origin `agent` |
| Message-origin root with no application author (R8-F2 stand-in) | same test, emailed second message | model told `workflow.provisioning_forbidden`; still one decision; charter unchanged |
| An ineligible approver: unavailable, nothing parks, run completes | `blueprint_tool_apply_with_an_approver_gone_from_the_company_is_unavailable` | member removed through `CompanyInvitePersistence::remove_member`; answer has the code and "current company member"; 0 decisions; no application; run completes |
| Decision page plan for the viewer, as the apply | `blueprint_review_plans_the_proposal_for_its_viewer` | owner: current digest = proposed, grouped under root, permitted, approvable; member: not permitted, not approvable; after a charter change: stale |
| Agents an archive affects (B1-R2-S1) | `blueprint_review_names_the_agents_an_archive_affects` | archive of `old` grouped under `old` with "affects agents: Assistant" |
| Rendering: grouping, call-outs, escaping | `blueprint_plan_groups_operations_by_unit_and_calls_out_grants_budgets_archives_run_as` | unit order, notes, escaped detail, Approve enabled |
| Not-permitted disables Approve | `blueprint_plan_not_permitted_disables_approve` | badge, notice, `approve` disabled, `reject` enabled |
| Stale / refused / unavailable disable Approve | `blueprint_plan_stale_or_unavailable_disables_approve` | notices; `approve` disabled |
| Other decisions unchanged; settled shows no plan | `blueprint_plan_absent_or_settled_leaves_the_page_as_before` | no plan section; Approve as before |

**What stand-ins leave unproved.**
- r9's "with the copier removed from the company" cannot run as written: the copier is also the copy's run-as, so
  removing them stops the run before the tool. The stand-in removes the member approver named by the step
  (`ApproverRule::Member` through `approvers_by`); the params-rooted path to the same `park` is proved by the
  library-copy test.
- The route's gating (`ProtectedAction`, `waiting`, unrestricted) and the `WorkflowServices` wiring have no
  route-level test: the adapter (`review_on`) and the renderer are tested separately.
- A plan larger than `MAX_LISTING_BYTES` (the `omitted` path) has no test.

### Test-name accounting (B3)

Added: the eight named above plus the composer test. Updated: `library_builder_copy_keeps_its_grants_on_an_explicit_model`
(three → six grants; `approvers` assertion), the Builder's library test, the decision-page callers (new
`review` argument). Removed: none in B3 (B2's mail-origin test removal is recorded under B2).

### Checks (B3)

- **fmt:** clean. **clippy** (`--lib --tests`): the same 10 warnings in untouched files as B1/B2, none in a changed
  file (`logs/10B-P05-B3-clippy.txt`).
- **Focused suites** (`cargo test --lib -- blueprint_ provisioning_runtime_tests pages::workflow_decision
  agent_workflow builtin_agent_library action_approval_review reviewer_principal attention_decision
  channel_call_views follow_reviewer provisioning_blueprint delegated_builder company_agent`): 212 passed, 5 ignored
  (serial) (`logs/10B-P05-B3-focused.txt`, load ~8).
- **Route test after the grant fix** (`-- library_builder_copy builtin_agent_library agent_builder`): 8 passed,
  twice (load ~15). A first run failed `unit_model_default_agent_builder_model_follows_the_placement_reach`
  (`provisioning_dispatch_tests`, "the call commits a receipt") under load; it passes alone and in both reruns, the
  same load-sensitivity B2 recorded for `provisioning_dispatch_tests`.
- **Stack budget** (`scripts/stack-budget.sh --offline -- blueprint_tool_ blueprint_approval_ blueprint_review_
  workflow_action_approval_ library_builder_copy provisioning_runtime_tests`, 2 MiB): 74 passed
  (`logs/10B-P05-B3-stack-budget.txt`). Its first run caught the stale three-grant expectation (fixed above).
- **Serial gate** (`scripts/blueprint-hold-budget.sh --offline`): 5 passed; the approved call's company row was
  free 838.8 ms into its action transaction (800 ms end), load 6.8–11 (`logs/10B-P05-B3-serial-gate.txt`).

## Corrections after `10B-P05-B3-R1` (2026-12-01)

B's R1 (`10B-P05-B3-R1-N1`) covered the decision-page path only and asked for a second pass over the rest.

- **F1 (low): live state shown to a non-manager.** `review` (`provisioning_blueprint_review.rs`) now gives an
  operation the viewer could not perform `detail = null` and no notes: its kind only, so no `from` values, removed
  principals, run-as or archive agent lists of a unit they do not manage. Permitted operations are unchanged. The
  frozen document (already on the page) shows what the agent stated. Tests: the member view in
  `blueprint_review_plans_the_proposal_for_its_viewer` (every operation not permitted, `detail` null, no notes) and
  in `blueprint_review_names_the_agents_an_archive_affects` (the member's plan never names "Assistant"). C007 r4
  item 13.
- **F2 (low): the route gate untested; the `omitted` path untested.** The gate moved into
  `pages::shows_blueprint_review(view)` (open, `ProtectedAction`, not `payload_restricted`), used by the route and
  again by the renderer, so a review passed for a restricted, settled or business view is not rendered.
  `blueprint_plan_gate_is_open_protected_actions_the_viewer_may_read` covers the predicate and the renderer for a
  projected (restricted) view and a business view. The byte bound moved into `group(operations, limit)`;
  `blueprint_review_bound_omits_what_does_not_fit_and_blocks_approve` (unit) proves the count, plan-order grouping
  and that `omitted > 0` blocks Approve. Still unproved: an HTTP request through `decisions::page` itself (the
  predicate and both callees are tested).
- **S1 (taken).** `review_on` recognises the proposal with `approves_as_actor` (target kind and contract name), the
  predicate that makes the approver the actor.
- **Checks.** fmt clean (`logs/10B-P05-B3-R2-fmt.txt`); clippy the same 10 untouched-file warnings
  (`logs/10B-P05-B3-R2-clippy.txt`); focused suites 211 passed, 5 ignored, load ~8 (`logs/10B-P05-B3-R2-focused.txt`);
  stack budget (`-- blueprint_review_ blueprint_tool_ library_builder_copy`) 22 passed
  (`logs/10B-P05-B3-R2-stack-budget.txt`). The serial gate is not rerun: no hold, dispatch or apply code changed
  since `logs/10B-P05-B3-serial-gate.txt`.

## Corrections after `10B-P05-B3-R2` (2026-12-01)

R2 (`10B-P05-B3-R2-N1`) passed R1's F1, F2 and S1 and covered the files R1 had not read.

- **R2-F1 (low): an agent a blueprint creates with `apply_blueprint` is not approving.** I first made the
  blueprint's create pass the document's built-ins to `create_company_agent_on`. The test for it showed the premise
  false: the product's draft save refuses to add a provisioning built-in ("Builder provisioning capabilities may
  only be kept or removed; they cannot be added"), so the whole apply is refused at `create_agent` and nothing is
  created. That change was reverted (no diff left in `onboarding.rs`, `provisioning_builder.rs`,
  `blueprint_apply/agents.rs`). Resolution, B's second option: **a blueprint cannot create an approving agent;
  a library copy (including one made at onboarding) is the only way.** This corrects r9 item 2's "for a person's
  blueprint that creates such an agent, it is the applying person" and C007 items 10–11 (now r5).
  `holds_an_approved_builtin`'s doc says so. Test: `blueprint_apply_by_a_person_cannot_grant_apply_blueprint`
  (`ApplyRefusal::Operation` on `create_agent`, "cannot be added", no agent).
  - Carried to p07: the plan does not refuse such a document for a person, so preview and plan show a digest the
    apply then refuses with `operation_refused`. The apply is the check (02D), so this is a preview/apply mismatch,
    not a hole; p06's docs should say a blueprint cannot grant provisioning tools.
- **R2-S1 (taken in part).** The Builder's prompt now says any `blueprint.too_large` means smaller parts, and only
  an apply's after approval spends that approval. The per-archive query stays (bounded by the cost budget).

## B3 acceptance (2026-12-01)

- **Accepted in phase** at `735ed572dd864c78669e1b6428418b4c6841ac6e811d98bef6b008e245c5b7c4` (base `964626c3`,
  exclusion `plan/10-blueprints/phases/p05/docs`), B's explicit PASS `10B-P05-B3-R3` (notes `…-R1-N1`, `…-R2-N1`,
  `…-R3-N1`). Root recomputed the digest; the R3 inputs pin verifies; `logs/10B-P05-B3-R3.evidence.json` validates
  (5 PASS). Coordination r20: 10B-C007 r5 published; no notice targets p05 unsatisfied.
- Findings: R1-F1, R1-F2 fixed; R2-F1 resolved as a record correction with a test; R1-S1 taken; R2-S1 taken in part.
- **Carried (optional, `10B-P05-B3-R3-S1`)** through 10B-C007 r6: to p07, the preview/apply mismatch for a new
  provisioning grant (a person-origin plan refusal would close it); to p06, a unit holding a Builder copy exports
  with the blueprint tools on it and re-applies only where the grant is kept; C007 item 11's first sentence dropped.
- Unverified by B (read only through tests or my logs): the full prompt text, the rest of `blueprint_plan`, the
  onboarding write (traced by me: `prepare_library_agent_on` sets `tool_bindings` before creation).

## Phase p05 combined check (2026-12-01)

- **Artifact** `e8304fd9dae27ab505e8296c16c889952865cac9355a15239df65e7c9f95205f`: B3's accepted code (`735ed572…`) plus record-only coordination edits (r21–r22: C007 r6,
  p05 responses satisfied). Code identical to the B3 acceptance.
- **Wider affected suite, 4 threads** (`cargo test --lib -- --test-threads=4 provisioning action_dispatch
  action_approval decision blueprint agent_workflow builtin_agent_library library_builder_copy company_agent
  onboarding`): 704 passed, 2 failed, 6 ignored, 23 min at load 7–13 (`logs/10B-P05-phase-combined.txt`). Both
  failures are in `provisioning_dispatch_tests`, the file B2 recorded as load-sensitive:
  - `unit_resource_selection_agent_builder_skills_follow_the_placement_reach`: `DatabaseTimeout` (the 2 s action
    bound) in parallel; passes alone (`logs/10B-P05-phase-combined-rerun.txt`).
  - `agent_address_create_builder_places_the_agent_in_a_department`: in parallel `Conflict("Workflow lifecycle
    revision or command conflict")`; alone at load 8–13 it fails intermittently (3 of 4 then 2 of 2 failing runs
    showed one `Conflict`, one `DatabaseTimeout`; 3 of 4 later runs passed). B2 logged it failing in parallel and
    passing serially. With temporary instrumentation of both `conflict()` producers and `write_error` (reverted,
    no diff left), one run passed and the next failed with `DatabaseTimeout`, so the `Conflict` source was not
    caught. The test drives seven sequential `create_agent` dispatches, each under the 2 s action bound; B3 adds
    nothing to a non-approving creation beyond a false `approving` flag. **Status: unproven-green under load,
    carried to p07** with the other timing-sensitive tests; not claimed as unrelated.

## Phase p05 acceptance (2026-12-01)

- **p05 accepted in phase** at `e8304fd9dae27ab505e8296c16c889952865cac9355a15239df65e7c9f95205f` (base `964626c3`,
  exclusion `plan/10-blueprints/phases/p05/docs`): B1 (`10B-P05-B1-R2`), B2 (`10B-P05-B2-R2`), B3 (`10B-P05-B3-R3`)
  and the combined check `10B-P05-PH-R1` (PASS, no finding). Root recomputed the digest. Not integrated: plan 10 is
  uncommitted until the user's word.
- **Carried to p07:** the timing-sensitive tests (two doop tests, p03's competing-holder test,
  `agent_address_create_builder_places_the_agent_in_a_department` and
  `unit_resource_selection_agent_builder_skills_follow_the_placement_reach`; decisive check: the same tests on the
  base under the same load); release figures and the production-limit action-path figure; the preview/apply
  mismatch on a new provisioning grant (C007 item 15); the `blueprint.hold_cancel_unavailable` count.
- **Carried to p06:** 10B-C006 r5 deployment notes, 10B-C007 r6 (the Builder's contract, items 1–15).

## Status

- 2026-12-01: **p05 accepted in phase** at `e8304fd9…205f` (`10B-P05-PH-R1`). Next: p06.
- 2026-12-01: B3 accepted in phase at `735ed572…b7c4` (`10B-P05-B3-R3`). Next: p05 combined check, then p06.
- 2026-12-01: B3 (05C + 05D) implemented and checked under gate r9 (TASK "B3 implementation"); review `10B-P05-B3-R1` requested.
- 2026-12-01: B3-R1 found F1, F2 (low); corrected (TASK "Corrections after `10B-P05-B3-R1`"); recheck and second pass `10B-P05-B3-R2` requested.
- 2026-12-01: B3-R2 found R2-F1 (low); resolved as a record correction with a test (TASK "Corrections after `10B-P05-B3-R2`"); recheck `10B-P05-B3-R3` requested.

- 2026-11-30: B2 implemented and checked (TASK "B2 implementation"); `10B-P05-B2-R1` found F1, F2 (low), corrected
  (TASK "Corrections after `10B-P05-B2-R1`"); B2 accepted in phase at `976594aa…892f` (`10B-P05-B2-R2`). Next: B3 (05C + 05D).

- 2026-11-30: B1 accepted in phase at `14c266e0…f2f1` (`10B-P05-B1-R2`). Next: B2 (05A + 05B tools and approval).

- Gate PASS (r4). B1 in progress: hold implemented and measured; r5 (D1.9 cost budget, D1.10 test builds) under
  review (`10B-P05-D1-R5`) before the cap is written.
