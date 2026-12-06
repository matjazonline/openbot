# 02 — Agent-authored procedure guardrails and paused bindings

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on [blueprint-integration-portability](../blueprint-integration-portability/README.md) and
[01-company-toggle.md](01-company-toggle.md). Unlocks agent-authored YAML procedures for companies
that opt in. The blueprint approval stays the only human review
([README](README.md#one-review-gate-the-blueprint-approval)); this document adds the static
guardrails the plan enforces before anyone is asked to approve, and the rule that an agent's apply
never turns a binding on for code it publishes in that apply.

No new version state is added: an agent-authored version is published as an ordinary version
when its blueprint is approved. Manual runs, schedules, and messages start only from active
bindings, so a paused binding runs nothing, and the existing activation, child-pinning, and
workflow-tool paths need no new checks.

## Batch 02A — Lifting `ProcedureSource` and static YAML guardrails

### Conditional unlock in `plan` (`src/application/blueprint/plan/procedures.rs`)
- Pass `allow_agent_procedures: bool` in `PlanInputs` (loaded from `companies.allow_agent_procedures`
  during both `plan_blueprint` and the locked `apply_blueprint` re-plan).
- When `self.agent_origin` is true:
  - If `!inputs.allow_agent_procedures`, refuse with `RefusalCode::ProcedureSource` (exact existing
    behavior for companies that have not opted in).
  - If `inputs.allow_agent_procedures`: allow carried `ProcedureSpec` subject to the agent YAML
    guardrails below.

### No local machine execution: the compiler's refused step kinds
Carried procedures already compile with a list of refused step kinds (`Scope.refused_kinds` in
`src/adapters/persistence/blueprint_plan.rs`, passed through `carried_procedure_on` and
`publish_procedure_on` to `compile_bundle` in `src/application/workflow/lifecycle/definitions.rs`).
Today it holds the steps the deployment does not run (`UNHANDLED_STEP_KINDS` without a memory
provisioner).

- For an agent's plan, the plan read and the locked apply re-plan compile with that list plus
  `local_agent.run` (a second static list per deployment case, since `refused_kinds` is
  `&'static [&'static str]`).
- `compile_bundle` refuses the step at `/steps/<id>/type` with `workflow.unsupported_step`, and the
  plan reports it as it reports any compile diagnostic (`blueprint.invalid` at
  `unit.procedures[…].source`). Give the refusal a reason so the message says why: "not available
  to an agent's blueprint" rather than "not available in this deployment".
- No new refusal code and no separate step-kind scan. A person's plan keeps compiling with the
  deployment's list only.

### Audit summary (`CarriedBundle`)
Extract a structured `ProcedureAuditSummary` from every compiled `CarriedBundle` during
`carried_procedure_on` (populated directly from the compiled workflow graph — never from regex over
raw YAML). It feeds the guardrails below and the decision-page callouts in
[03A](03-decision-page-review-and-verification.md#batch-03a--the-blueprint-decision-page-as-the-procedure-review):

- `step_kinds: BTreeSet<String>` (every step type in the compiled graph)
- `invoked_agents: Vec<AgentKey>` (every `agent.run` / `ai.classify` / `decision.agent` target)
- `outbound_messages: Vec<OutboundMessageSummary>` (`message.send`, `message.reply`, `message.ask`
  and whether destinations are literal/dynamic/external)
- `desk_calls: Vec<DeskCallSummary>` (every `channel.call` target desk, literal or dynamic; the
  called desk's workflow runs under that desk's own run-as identity, not this procedure's)
- `http_operations: Vec<SelectedOperationSummary>` (connection slug, unit, access level, operation)
- `mcp_operations: Vec<SelectedOperationSummary>` (connection slug, unit, access level, operation)
- `child_workflows: Vec<Uuid>` (`workflow.call` targets)
- `has_human_gate: bool` (`decision.human` present)

### Refusals for `Origin::Agent` in `agent_rules::check`

1. **No out-of-scope or privileged agent invocation:** Refuse any `agent.run` (or AI step) naming:
   - an agent in the Builder run's `selected_agents` (`RefusalCode::SelfChange`);
   - an agent holding any provisioning built-in tool (`RefusalCode::ProvisioningGrant`);
   - an agent not placed in the Builder run's unit subtree (`RefusalCode::OutsideRunUnit`).
2. **No changing shared procedures:** On `UpdateProcedure`, refuse when the existing procedure has
   an active binding on a desk outside the plan's target unit subtree (`RefusalCode::OutsideTarget`).
   Inside the subtree the approver manages every desk the procedure runs on, sees the diff, and
   sees each live desk the apply switches to the new version (03A). Builder may create new
   procedures under its subtree and update procedures there, including ones it authored earlier.
3. **Tighter per-apply bounds for agent-authored procedures:** Cap at e.g. `MAX_AGENT_PROCEDURES =
   4` per blueprint apply and `MAX_AGENT_PROCEDURE_BYTES = 16 * 1024` per procedure source so
   proposals stay reviewable, fit cleanly under the 64 KiB tool-argument bound, and can always be
   shown in full on the decision page (03A disables Approve otherwise).

### Focused checks (Batch 02A)
- Planner & persistence tests (`blueprint_agent_procedure_rules_`):
  - Company toggle `false` → `RefusalCode::ProcedureSource` (unchanged default).
  - Company toggle `true` → valid slot-based HTTP/MCP procedure plans cleanly.
  - `local_agent.run` in an agent's plan is refused as `workflow.unsupported_step` at the step's
    path with the agent reason; the same source in a person's plan compiles.
  - `agent.run` naming Builder or another unit's agent, an agent holding a provisioning tool,
    updating a procedure with an active binding outside the target subtree, and exceeding the
    per-apply procedure count or byte caps are all refused with exact refusal codes and paths.
  - The audit summary lists every `channel.call` target desk.
  - Competing toggle-off by company owner while an `apply_blueprint` approval is pending causes
    `apply_blueprint` to refuse inside the company-locked transaction with zero writes.

## Batch 02B — An agent's apply never turns on code it publishes

### Rule (`src/application/blueprint/plan/bindings.rs`, `agent_rules.rs`)
In a plan with `Origin::Agent`, for every binding whose procedure the same plan creates or
changes (`CreateProcedure` / `UpdateProcedure` on that id):

- **New binding:** created paused. An omitted `active` defaults to `false` instead of Blueprint
  v1's `true`; an explicit `active: true` is refused with `RefusalCode::AgentActivation` (new,
  `blueprint.agent_activation`): "an agent's plan does not turn on a procedure it adds or changes;
  a person turns the binding on after the apply".
- **Existing paused binding:** `active: true` is refused the same way; it stays paused (and moves
  to the new version as the planner already moves it).
- **Existing active binding** that the document moves onto the new version
  (`UpdateBinding.changes.version`): stays active. The plan records it so the decision page names
  the desk and the version it leaves (03A); the approver consents to the switch explicitly.

Everything else keeps today's behavior: bindings to procedures the plan does not change,
responders, templates, and every person's own plan (a person's own blueprint is their review).
The rule lives in `plan`, so the preview, the tool, and the apply agree, and the locked apply
re-plan enforces it again.

### Turning a binding on afterwards
- A desk manager uses the binding's existing Activate toggle (`BindingService::activate`, with its
  current authority and `selectable_version_on` checks, unchanged).
- Or Builder proposes a later blueprint that sets `active: true` on that binding without changing
  the procedure; its approval is the person's decision to turn it on, and its callouts show the
  procedure the binding runs (03A).

### Focused checks (Batch 02B)
- Planner & runtime tests (`blueprint_agent_activation_`):
  - An agent plan creating a procedure and a binding with omitted `active` applies with the binding
    paused; messages to the desk produce 0 runs and 0 HTTP/MCP hits.
  - Explicit `active: true` on that binding, or on an existing paused binding to a changed
    procedure, is refused with `blueprint.agent_activation` at the binding's path.
  - The desk manager's Activate toggle turns it on; the next message runs the procedure.
  - An agent plan updating a procedure whose binding is live moves the binding to the new version
    and keeps it active; the plan output names the desk and the version it left.
  - A later agent plan that leaves the procedure unchanged may set `active: true`.
  - A person's own plan with the same document keeps today's defaults (`active` omitted → on).

## Batch 02C — Agent Builder prompt & workflow grammar guidance

- Update `AGENT_BUILDER_PROMPT` in `src/application/use_cases/builtin_agent_library.rs`:
  - Explain when to use a standard responder desk vs a custom YAML procedure (prefer responder
    desks and shipped templates; author a custom YAML procedure only when
    `available.capabilities.allow_agent_procedures` is `true` and the job needs deterministic
    multi-step orchestration or HTTP/MCP workflow steps).
  - Instruct Builder to declare abstract resource slots in workflow YAML, map them in
    `procedures[].operations` and `desks[].bindings[].resources` using exact slugs from
    `available.http_connections` and `available.mcp_connections`, and leave `active` unstated (or
    `false`) on bindings to procedures it adds or changes.
  - Instruct Builder to tell the user clearly after `apply_blueprint` succeeds that the procedure
    is published and its new desk bindings are paused, and that a desk manager turns each one on
    with the binding's Activate toggle (or by approving a follow-up blueprint that turns it on).
  - On a rejected proposal, revise using the reviewer's feedback and propose again with the same
    procedure `id`.
- Add a concise, bounded workflow YAML v1 authoring reference (or compact `workflow_grammar` section
  in `available` when `allow_agent_procedures` is `true`, keeping total `read_unit_blueprint`
  output within `MAX_BLUEPRINT_RESULT_BYTES = 63 KiB`) listing allowed step types (without
  `local_agent.run`), slot syntax, and expression forms so Builder produces valid YAML in minimal
  iterations.

### Focused checks (Batch 02C)
- Prompt contract tests in `builtin_agent_library.rs` and scripted Builder runtime tests
  (`builder_authored_procedure_runtime_`): Builder reads `available`, plans a slot-based HTTP/MCP
  procedure, fixes a compiler diagnostic on retry, proposes `apply_blueprint`, human approves the
  blueprint → procedure is published with its binding paused → desk manager turns the binding on
  → inbound message executes the procedure end to end.

## Exit criteria

With `allow_agent_procedures = true`, Agent Builder can design, compile-check, and propose custom
slot-based YAML procedures with HTTP/MCP operations and desk bindings. Static guardrails refuse
unsafe sources before approval, the person approving the blueprint is the only reviewer, and no
agent's apply turns on a binding for code it publishes in that apply.
