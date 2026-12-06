# Phase `p02` Task Record — Agent-authored procedure guardrails and paused bindings

## Metadata
- **Plan:** `builder-workflow` (`/Users/mac02/dev/openbot/plan/builder-workflow/README.md`)
- **Phase ID:** `p02`
- **Source requirements:** `/Users/mac02/dev/openbot/plan/builder-workflow/02-agent-procedure-guardrails-and-paused-bindings.md`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p02/docs`
- **Root / Author (A):** conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`, Gemini 4 Neon (High)
- **Reviewer (B):** `8c960aad-821f-496e-b18c-d889d4e1f39a` (`TypeName: "reviewer"`, Gemini 4 Neon High fallback — `Claude and GPT models` `3p-weekly` at `0%` remaining)
- **Context handling:** Antigravity host-default auto-compaction (~512k); no 75% auto-compaction override available.
- **Worktree / branch:** `/Users/mac02/dev/openbot`, branch `main`
- **Starting commit / review base:** `0bbaa083386b44b86f130d4683e46b4d4d2232a5` (with accepted `p01` digest `6b6d461fc1b0bd7c180376937aed88264f23469a1707db7eaa1027c33e74d699`)
- **Current HEAD / digest:** `3f756790f2e047862ea2defb1f1b7fe1cbde89e9bbb6c82f99870fa8cbeabf3c` (`BW-P02-B1-R2`, **PASS** via `BW-P02-B1-R2-N1`, re-verified unchanged)
- **Snapshot exclusions:** `plan/builder-workflow/COORDINATION.md`, `plan/builder-workflow/phases/p01/docs`, `plan/builder-workflow/phases/p02/docs`
- **Prerequisites:** Phase `p01` (`accepted in phase`); architecture gate `BW-P02-D1` **PASSED** (`BW-P02-D1-R2-N1`).
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/builder-workflow/COORDINATION.md` (last checked rev `2`, pinned at `logs/coordination-rev2.md`).
- **Status:** `accepted in phase` (`BW-P02-B1-R2-N1`).

## Architecture Gate Proposal (`BW-P02-D1`, Revision 2)

### Scope
Design all security boundaries, compiler refused-kind plumbing, transitive compiled `ProcedureAuditSummary` extraction, `agent_rules` guardrails, paused-binding rules, concurrency invariants, and Agent Builder prompt/grammar guidance for Batches 02A, 02B, and 02C before editing code.

### Key Architectural Decisions

#### D1.1 — Conditional unlock & TOCTOU-free company toggle check
- Add `pub allow_agent_procedures: bool` to `PlanInputs` (`src/application/ports/blueprint.rs`), read from `SELECT allow_agent_procedures FROM companies WHERE id = $1` inside `blueprint_plan::read`.
- Both `plan_blueprint` / `proposal_refusal_on` / `review_on` (`provisioning_blueprint_tools::plan_on`) and the company-locked `apply_blueprint` re-plan (`blueprint_apply::planned_on`, holding `companies FOR NO KEY UPDATE` via `begin_department_write_with_accounts` / `lock_team`) read `allow_agent_procedures` through `blueprint_plan::read`.
- Because `CompanyUseCases::update_company_for_user` executes `UPDATE companies ... WHERE id = $6 AND user_id = $7`, a competing owner toggle-off serializes strictly at the `companies` row lock with `apply_blueprint` (zero deadlock): if toggle-off commits first, `apply_on`'s re-plan reads `false` and refuses with `RefusalCode::ProcedureSource` inside the savepoint with zero writes; if `apply_on` locks first, it completes atomically before toggle-off proceeds.
- **Short-circuit read cost (F7):** In `blueprint_plan::read`, when `scope.agent_origin && !allow_agent_procedures`, skip compiling `names.carried` (leave `PlanInputs.carried` empty; `plan/procedures.rs::disposition` immediately refuses any carried procedure with `RefusalCode::ProcedureSource`).
- In `plan/procedures.rs::disposition`:
  - When `self.agent_origin && !self.inputs.allow_agent_procedures`: refuse with `RefusalCode::ProcedureSource` (exact existing behavior).
  - When `self.agent_origin && self.inputs.allow_agent_procedures`: unchanged existing procedures (`changes.is_empty()`) return `Disposition::Unchanged` without counting against per-apply caps or re-checking compile; created/updated procedures are subject to all guardrails below.

#### D1.2 — Structured deployment vs agent-only refused step kinds & transitive child check (F1, F3)
- Introduce a typed `RefusedStepKinds` struct in `src/application/workflow/lifecycle/definitions.rs`:
  ```rust
  #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
  pub struct RefusedStepKinds {
      pub deployment: &'static [&'static str],
      pub agent_only: &'static [&'static str],
  }
  ```
  - Static helper constructors: `RefusedStepKinds::deployment(kinds)` (`agent_only: &[]`) and `RefusedStepKinds::for_agent(deployment)` (`agent_only: &["local_agent.run"]`).
- Update `compile_bundle` to accept `refused: RefusedStepKinds` (or keep `compile_bundle` forwarding to `compile_bundle_with_policy` for non-blueprint callers, with `procedure_bundle_on` passing `RefusedStepKinds`):
  - Check the root bundle AND every transitive child bundle in `bundle.children()` (walking a worklist with a visited `HashSet<VersionId>`):
    - In the root bundle: if `refused.deployment.contains(&step_type)`, return `workflow.unsupported_step` at `/steps/{id}/type` with `"Step kind {step_type} is not available in this deployment"`; else if `refused.agent_only.contains(&step_type)`, return `workflow.unsupported_step` at `/steps/{id}/type` with `"Step kind {step_type} is not available to an agent's blueprint"`.
    - In any transitive child bundle (`bundle.children()`): if `refused.agent_only.contains(&step_type)`, refuse with `workflow.unsupported_step` at the calling root step's path (or child workflow path) with `"Step kind {step_type} in child workflow {child_wf_id} is not available to an agent's blueprint"` so a human-published `local_agent.run` child cannot be invoked via `workflow.call` / `flow.repeat` (F1).
- Wire `agent_origin: bool` and `RefusedStepKinds` through **all** compile and publish paths (F3):
  - `blueprint_plan::Scope`: carries `pub agent_origin: bool` + `pub refused_kinds: &'static [&'static str]` and derives `RefusedStepKinds::for_agent(scope.refused_kinds)` when `scope.agent_origin` is true else `RefusedStepKinds::deployment(scope.refused_kinds)`.
  - `provisioning_blueprint_tools::plan_on` (covers `plan_blueprint`, `proposal_refusal_on`, and `review_on`): sets `agent_origin: true`.
  - `blueprint_apply::planned_on`: sets `agent_origin: matches!(command.origin, ApplyOrigin::Agent(_))`.
  - `blueprint_apply/procedures.rs::create` & `update` -> `CarriedWrite` -> `publish_procedure_on`: sets `agent_origin: matches!(context.command.origin, ApplyOrigin::Agent(_))` and passes `RefusedStepKinds`.
  - `blueprint::plan_inputs` (person preview/apply): sets `agent_origin: false`, so `local_agent.run` continues compiling for humans unchanged.

#### D1.3 — Transitive `ProcedureAuditSummary` extracted directly from compiled `PublishedBundle` (F1, F2, F5)
- Add `pub audit: ProcedureAuditSummary` to `CarriedBundle` (`src/application/ports/blueprint.rs`), extracted in `carried_procedure_on` directly from the compiled `PublishedBundle` AND all transitive `bundle.children()` (visited once per `VersionId`, never regex over raw YAML):
  - `step_kinds: BTreeSet<String>` — every `step.step_type.as_str()` across root and all transitive child definitions.
  - `uses_agent_role: bool` (plus offending step ids `agent_role_steps: Vec<String>`) — true whenever any `RoleRequirement` across `bundle` or any transitive child has `need == RoleNeed::Agent` (from `bundle_role_requirements(&bundle)` and each child). Note: `RoleNeed::People` (`decision.human` reviewers) remains allowed (F2 Option A).
  - `invoked_agents: Vec<InvokedAgentSummary>` — every agent referenced by `agent.run`, `ai.classify`, or `decision.agent` across root AND all transitive children (via `publication::reference_uses` / `bundle.snapshots().agents`), sorted and deduplicated by slug, carrying:
    - `slug: String`
    - `step_kinds: BTreeSet<String>`
    - `uses_tools: bool` (`AgentUseMode::Tools` — i.e., `agent.run`)
    - `existing: Option<InvokedExistingAgent>` (`agent: AgentId`, `principal: PrincipalId`, `home_unit: Option<DepartmentId>`, `has_provisioning_tool: bool`, `has_channel_call_tool: bool`):
      - Queried in SQL for every existing invoked agent (even if NOT named in `unit.agents`).
      - **Dual draft + published tool check (F5):** `has_provisioning_tool` is true if EITHER the agent's live draft `agent_tool_bindings` OR its captured published `ResolvedAgent.tools()` (in `bundle.snapshots().agents` across root & transitive children) holds any provisioning built-in tool. Likewise `has_channel_call_tool` checks both draft `agent_tool_bindings` and published `ResolvedAgent.tools()` for `AgentBuiltinTool::ChannelCall`.
      - Also check if any transitive child workflow has `owner_agent_id IS NOT NULL` (an agent's direct workflow such as Builder's own workflow): include that owner agent in `invoked_agents` (with `existing: Some(...)` populated from SQL) so calling Builder's own workflow or an out-of-subtree/privileged agent's direct workflow via `workflow.call` is caught by the exact same `SelfChange` / `ProvisioningGrant` / `OutsideRunUnit` guardrails (F1)!
  - `outbound_messages: Vec<OutboundMessageSummary>` — every `message.send`, `message.reply`, `message.ask` step across root & transitive children (`step_id`, `kind`, `destination_kind: LiteralInternal | Dynamic | ReplyToSender`).
  - `desk_calls: Vec<DeskCallSummary>` — every desk call across root & transitive children:
    - Any `tool.call` step with literal `tool == "channel.call"` (extracting literal `channel_id` UUID -> resolved desk slug, or `Dynamic`), AND
    - Any `agent.run` step whose invoked agent holds `channel.call`:
      - For existing agents: from `existing.has_channel_call_tool`.
      - **For blueprint-created or blueprint-updated agents (F5):** combine in pure `plan`/`preview` with `Operation::CreateAgent.tools` and `Operation::UpdateAgent.changes.tools` (if a blueprint grants `AgentBuiltinTool::ChannelCall` to an agent invoked by the procedure, or removes it on update, pure `plan`/`preview` reflects the effective post-plan `ChannelCall` grant cleanly — and `carried_procedure_on` populates `desk_calls` for existing agents while a shared helper `effective_desk_calls(audit, steps)` merges planned `CreateAgent`/`UpdateAgent` `ChannelCall` grants for both `agent_rules` and Phase 03A `preview::callouts`!).
  - `http_operations: Vec<SelectedOperationSummary>` & `mcp_operations: Vec<SelectedOperationSummary>` — `(slot: Option<ResourceName>, connection_slug: String, unit_slug: String, access_level: AccessLevel, operation: TypeName)` populated from `PublicationSelections` + batched SQL lookup of each connection's `slug`, `unit.slug`, and `access_level` (plus any HTTP/MCP operations captured in transitive child workflows!).
  - `child_workflows: Vec<Uuid>` — sorted unique child `WorkflowId` UUIDs from `bundle.children()`.
  - `has_human_gate: bool` — `definition.steps.values().any(|s| s.step_type.as_str() == "decision.human")` across root & transitive children.

#### D1.4 — Static guardrails & chain loading for `Origin::Agent` (`blueprint_plan.rs`, `plan/procedures.rs`, `plan/agent_rules.rs`) (F2, F4, F5, F7)
1. **Complete ancestor chains in `blueprint_plan::read` (F4):**
   - After `workflows(...)` returns `procedures` and `carried`, collect every `DepartmentId` in:
     - `procedures[].managing_units`
     - `carried[].compiled.ok().audit.invoked_agents[].existing.home_unit`
   - Fetch ancestor chains for any unit IDs not already in `chains_read` via `chains(db, company, &missing)` and append them to `PlanInputs.chains`.
   - This ensures `self.index.inside_target(*unit)` and `agent_rules` subtree checks NEVER produce false negatives for unnamed descendant units!
2. **Per-apply bounds for agent-authored procedures (F7):**
   - `pub const MAX_AGENT_PROCEDURES: usize = 4;`
   - `pub const MAX_AGENT_PROCEDURE_BYTES: usize = 16 * 1024;`
   - In `plan/procedures.rs`:
     - For `self.agent_origin && allow_agent_procedures`: after checking whether an existing live procedure is `Disposition::Unchanged` (unchanged procedures do not count!), check `spec.source.len().max(carried.source.len()) > MAX_AGENT_PROCEDURE_BYTES` **before** consulting `carried.compiled` -> refuse with `RefusalCode::TooLarge` at `{path}.source`.
     - Count created/updated agent procedures **once** in `Planner::procedure` (not in `disposition`, which runs in both `carry_procedures` and `procedure`): increment `self.agent_procedures_changed += 1` on each `CreateProcedure`/`UpdateProcedure`; if `> MAX_AGENT_PROCEDURES`, refuse with `RefusalCode::TooLarge` at `{path}` instead of pushing the step.
3. **No changing shared procedures (F4):**
   - Reuse existing `live.managing_units` (which `blueprint_bindings::managing_units` already computes across ALL active company-wide bindings using `COALESCE(channel.department_id, root.id)` — covering both desk-bound and company-wide `channel_id IS NULL` active bindings!).
   - With F4's missing-chain loading in `blueprint_plan::read`, `live.managing_units.iter().all(|unit| self.index.inside_target(*unit))` accurately allows updates when every active binding is inside the target subtree and refuses with `RefusalCode::OutsideTarget` at `.id` whenever any active binding is on a desk outside the target subtree (or company-wide at root when target is a child unit).
4. **No role-based agent invocation in agent procedures (F2 Option A):**
   - In `agent_rules::check`: for every `CreateProcedure`/`UpdateProcedure` step, if `audit.uses_agent_role` is true, refuse with `RefusalCode::Invalid` at `operations[{index}]` (`"an agent's procedure may not select agents by unit role; name explicit agents in this run's unit subtree"`). `decision.human` (`RoleNeed::People`) remains allowed.
5. **No out-of-scope or privileged agent invocation (F1, F5):**
   - In `agent_rules::check`, for every `CreateProcedure`/`UpdateProcedure` step, inspect every `InvokedAgentSummary` in `audit.invoked_agents` (which covers root + transitive children + direct owner agents of called child workflows):
     - **If `existing: Some(info)`:**
       - `selected_agents` contains `info.agent` or `info.principal` -> refuse `RefusalCode::SelfChange`.
       - `info.has_provisioning_tool` is true -> refuse `RefusalCode::ProvisioningGrant` (even if an `UpdateAgent` in the same plan would try to strip it; Builder must not invoke provisioning-capable agents).
       - Home unit reachability: let `effective_home = info.home_unit.unwrap_or(root_unit_id)`. Check `effective_home` is at or below `own_unit` using `PlanInputs.chains` (i.e. `chain_of(effective_home).contains(&own_unit)`). **Do NOT allow a same-plan `AddMember` to smuggle an existing outside-`own_unit` agent into scope** (F5). If not in `own_unit`'s subtree -> refuse `RefusalCode::OutsideRunUnit`.
     - **If `existing: None`** (an agent assumed to be created by this blueprint):
       - Verify a matching `Operation::CreateAgent(created)` with `created.slug.as_str() == invoked.slug` exists in `steps` (F5); otherwise refuse `RefusalCode::UnknownReference`. (Its unit is already at or below `target <= own_unit`, and `grants_provisioning` already blocks creating it with any provisioning tool.)

#### D1.5 — Paused bindings & live-desk switch visibility (Batch 02B, F6)
- Add `RefusalCode::AgentActivation` (`#[serde(rename = "blueprint.agent_activation")]`).
- Add `pub version_number: u64` to `PlanBinding` (loaded from `workflow_versions.draft_revision`).
- Add `LiveDeskSwitch` (`binding: Uuid`, `desk: Uuid`, `desk_slug: ChannelSlug`, `procedure: Uuid`, `from_version: Uuid`, `from_version_number: u64`) and `pub live_desk_switches: Vec<LiveDeskSwitch>` on `ChangePlan` (outside `plan_digest`; `UpdateBinding.changes.version` is already digested).
- In `plan/bindings.rs`:
  - `publishes_procedure(resolved)` = `matches!(resolved.target, BindingTarget::Procedure { version: ProcedureVersion::Carried, .. })`.
  - When `self.agent_origin && publishes_procedure(&resolved)`:
    - **New binding (`create_binding`):**
      - `spec.active == Some(true)` -> refuse `RefusalCode::AgentActivation` at `{at}.active` (`"an agent's plan does not turn on a procedure it adds or changes; a person turns the binding on after the apply"`).
      - `spec.active` is `None` or `Some(false)` -> create with `active: false`.
    - **Existing paused binding (`update_binding`, `!live.active`):**
      - `spec.active == Some(true)` -> refuse `RefusalCode::AgentActivation` at `{at}.active`.
      - Otherwise stays paused while updating `version` / `resources` / `params` / `trigger`.
    - **Existing active binding (`update_binding`, `live.active`):**
      - Stays active when `spec.active` is `None` or `Some(true)`.
      - **Only when `live.active && spec.active != Some(false) && changes.version.is_some()`** (F6), push `LiveDeskSwitch` onto `self.live_desk_switches`!
  - **Schema compatibility for `PLAN_BLUEPRINT` (F6):** `PLAN_BLUEPRINT`'s tool output schema has `additionalProperties: false`. Do NOT add unexpected top-level keys to `tools::plan_result`; instead emit `"Live desk {desk_slug} switches from version {from_version_number} to this change on approval"` in `preview::callouts` on `Operation::UpdateBinding` (so `plan_blueprint` surfaces it in `operations[].callouts` with zero schema breakage, and `ChangePlan.live_desk_switches` is also directly available to `preview` and Phase 03A decision-page rendering!).
  - Unchanged procedures (`ProcedureVersion::Published(_)`), responders, templates, and `Origin::Person` keep exact existing defaults (`active` omitted -> `true`).

#### D1.6 — Agent Builder prompt & bounded `workflow_grammar` (Batch 02C, F7)
- Update `AGENT_BUILDER_PROMPT` in `src/application/use_cases/builtin_agent_library.rs`:
  - Preserve every existing clause tested by `agent_builder_is_granted_the_provisioning_tools_and_told_their_rules`.
  - **Word guard (F7):** Never use the word `"channel"` (case-insensitive) in new prompt text (respects `desk_wording_agent_builder_prompt_says_desk`).
  - Add concise clauses covering: prefer responder desks and shipped templates; author custom YAML procedures only when `available.capabilities.allow_agent_procedures` is `true` and deterministic multi-step orchestration or HTTP/MCP steps are needed; declare abstract resource slots in workflow YAML, map them in `procedures[].operations` and `desks[].bindings[].resources` using exact slugs from `available.http_connections` and `available.mcp_connections`, and leave `active` unstated (or `false`) on bindings to procedures added or changed; after `apply_blueprint` succeeds, tell the user the procedure is published with new desk bindings paused and a desk manager turns each one on with the Activate toggle (or a follow-up blueprint); on rejection, revise from reviewer feedback and propose again with the same procedure `id`.
- In `provisioning_blueprint_tools::available_on`:
  - When `allow_agent_procedures == true`, include `"workflow_grammar"` (~1–1.5 KiB, keeping `read_unit_blueprint` well within `MAX_BLUEPRINT_RESULT_BYTES = 63 KiB`), filtering step types from `registry::TYPES` by excluding **both** `"local_agent.run"` and every kind in `deployment.refused_kinds()` (F7), plus minimal slot syntax, `http.request`/`mcp.call` inputs, expression forms (`literal`, `ref`, `object`), and routes (`success`, `choices`).
  - Omit `"workflow_grammar"` when `allow_agent_procedures == false`.

## Acceptance Mapping (Verification Plan for `BW-P02-B1`)
| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| 02A-1: Toggle unlock & `local_agent.run` compiler refusal | `plan/procedures.rs`, `compile_bundle_with_policy`, `blueprint_plan.rs`, `blueprint_apply` | Toggle `false` -> `ProcedureSource`; `true` -> slot-based HTTP/MCP procedure plans; `local_agent.run` (direct AND via transitive `workflow.call` child) refused as `workflow.unsupported_step` with `"not available to an agent's blueprint"` for agents only, compiles for persons; deployment-refused kinds keep deployment reason | `blueprint_agent_procedure_rules_toggle_local_agent_and_guardrails` (`logs/p02-focused-tests.txt`, `logs/BW-P02-B1-R1.evidence.json`) | PASS |
| 02A-2: Agent guardrails, audit summary, and competing toggle-off | `agent_rules.rs`, `extract_procedure_audit_on`, `preview::effective_desk_calls`, `blueprint_apply` | `agent.run` naming Builder (`SelfChange`), out-of-subtree agent (`OutsideRunUnit`), or provisioning-tool agent (`ProvisioningGrant`) refused; `with.role` agent step refused; update with active binding outside target subtree (`OutsideTarget`) refused (while unnamed inside-subtree child binding succeeds); >4 procedures or >16 KiB source (`TooLarge`) refused; `audit` captures `channel.call` (both existing DB snake_case `"channel_call"` and same-blueprint `CreateAgent` via `effective_desk_calls`) + steps/ops/agents/gates; concurrent toggle-off vs `apply_blueprint` behind `Barrier` yields atomic outcome with zero partial writes | `blueprint_agent_procedure_rules_toggle_local_agent_and_guardrails`, `blueprint_agent_procedure_rules_competing_toggle_off_races_apply` (`logs/p02-focused-tests.txt`, `logs/BW-P02-B1-R1.evidence.json`) | PASS |
| 02B-1: Paused bindings & live-desk switch tracking | `plan/bindings.rs`, `ChangePlan.live_desk_switches`, `preview::callouts_for_plan`, `BindingService::activate` | Omitted `active` on new binding to carried procedure -> paused (0 runs, 0 HTTP/MCP hits); explicit `active: true` on new or paused binding -> `blueprint.agent_activation`; Activate toggle turns it on and next message runs (real HTTP + MCP); updating procedure with live binding keeps it active and names desk + version left (`Live desk \`billing-eu\` switches from version 1 to this change on approval`), unless `active: false` pauses it; unchanged procedure allows `active: true`; person plan keeps `active` omitted -> `true` | `blueprint_agent_activation_paused_by_default_refuses_true_and_tracks_live_switches` (`logs/p02-focused-tests.txt`, `logs/BW-P02-B1-R1.evidence.json`) | PASS |
| 02C-1: Prompt contract & Builder runtime E2E | `builtin_agent_library.rs`, `available_on` (`workflow_grammar`), `WorkflowAgentRuntime` | Prompt contract + desk-wording tests pass; `available.workflow_grammar` present iff toggle true, filters `local_agent.run` + `refused_kinds`, stays within 63 KiB; scripted Builder reads `available`, plans HTTP/MCP procedure, fixes `local_agent.run` refusal on retry, applies -> approved -> published paused -> desk manager activates -> inbound message executes real HTTP + MCP end to end | `agent_builder_is_granted_the_provisioning_tools_and_told_their_rules`, `desk_wording_agent_builder_prompt_says_desk`, `builder_authored_procedure_runtime_reads_grammar_fixes_compile_and_executes` (`logs/p02-focused-tests.txt`, `logs/BW-P02-B1-R1.evidence.json`) | PASS |

## Check Results (`BW-P02-B1-R2`)
- **R1 findings resolved (`BW-P02-B1-R1-N1`):**
  - `B1-F1`: Updated `available.workflow_grammar` in `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs` to exact v1 compiler contracts (`http.request` `method`/`path`/`headers?`/`body?`, `agent.run` `context`/`output_schema`, `routes.choices` map `{choices: {<choice>: ...}}`, plus `required_top_level_fields`), and asserted those fields in `builder_authored_procedure_runtime_reads_grammar_fixes_compile_and_executes`.
  - `B1-F2`: Kept the live `Barrier::new(2)` race check in `blueprint_agent_procedure_rules_competing_toggle_off_races_apply` and added a deterministic companion check (plan while toggle ON -> toggle OFF -> `apply` with pre-planned `plan_digest` -> asserts `Err(ApplyRefusal::Refused)` with `RefusalCode::ProcedureSource` and `(0, 0)` rows written).
- `cargo fmt --all -- --check`: PASS
- `git diff --check`: PASS
- `cargo clippy --locked --offline --all-targets -- -D warnings`: PASS
- `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`: PASS
- Focused Phase 02 tests (`-- --list` = 6 tests): PASS (6 passed, 0 failed)
- Affected regression tests (`blueprint_carried_operations_`, `blueprint_binding_resources_`, `blueprint_plan_`, `blueprint_tool_`, `company_agent_procedures_toggle_`): PASS (83 passed, 0 failed)
- Evidence logs: `logs/p02-r2-build-checks.txt`, `logs/p02-r2-focused-tests.txt`, `logs/BW-P02-B1-R2.evidence.json` (plus `source_modules` 8/8 from R1 in `logs/p02-build-checks.txt`)
