# Phase `p02` Review Log

## Review Rounds

| Round | Gate / Scope | Note ID | Base / Snapshot | Verdict | Summary |
| --- | --- | --- | --- | --- | --- |
| R1 | Architecture Gate `BW-P02-D1` (D1.1–D1.6) | `BW-P02-D1-R1-N1` | `0bbaa083386b44b86f130d4683e46b4d4d2232a5` (pre-implementation) | **NEEDS REVISION** | 2 critical security bypasses (`workflow.call`/`flow.repeat` transitive children; role-based `ModelStep`), 4 high architectural gaps, 1 medium refinement |
| R2 | Architecture Gate `BW-P02-D1` rev 2 (D1.1–D1.6) | `BW-P02-D1-R2-N1` | `0bbaa083386b44b86f130d4683e46b4d4d2232a5` (pre-implementation) | **PASS** | All F1–F7 resolved cleanly; 1 non-blocking implementation note on SQL source of published agent tools |
| R3 | Implementation `BW-P02-B1-R1` (Batches 02A–02C) | `BW-P02-B1-R1-N1` | `25eb8fbfcad571da520444f59bbdb56a4f15a9836fb5b2c97b6f85df5b64af2a` | **FAIL** | Core guardrails, paused bindings, and SQL/TOCTOU logic are sound; 1 high defect in `available.workflow_grammar` (invalid YAML v1 schemas for `http.request`, `agent.run`, `routes.choices`) + 1 medium test-determinism gap on competing toggle-off refusal branch |
| R4 | Implementation `BW-P02-B1-R2` (Batches 02A–02C) | `BW-P02-B1-R2-N1` | `3f756790f2e047862ea2defb1f1b7fe1cbde89e9bbb6c82f99870fa8cbeabf3c` | **PASS** | `B1-F1` and `B1-F2` resolved cleanly; all focused, regression, clippy, and sqlx checks verified |

---

## `BW-P02-D1-R1-N1` — Independent Architecture Audit (`BW-P02-D1`)

- **Reviewed proposal:** `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p02/docs/TASK.md` (decisions D1.1–D1.6)
- **Derived requirements from:**
  - `/Users/mac02/dev/openbot/plan/builder-workflow/README.md`
  - `/Users/mac02/dev/openbot/plan/builder-workflow/02-agent-procedure-guardrails-and-paused-bindings.md`
  - `/Users/mac02/dev/openbot/plan/builder-workflow/03-decision-page-review-and-verification.md`
- **Verified workspace base:** `0bbaa083386b44b86f130d4683e46b4d4d2232a5` (plus accepted `p01` working-tree edits; no `p02` source edits yet).
- **Verdict:** **NEEDS REVISION** (resolve Findings 1–7 in `TASK.md` before coding `BW-P02-B1`).

### Verified Sound
- **D1.1 toggle-off TOCTOU serialization:** Confirmed `lock_team` (`src/adapters/persistence/company_level_authority.rs:L152-L154`) locks `companies(id)` with `FOR NO KEY UPDATE` under PostgreSQL `READ COMMITTED` in both `begin_department_write_with_accounts` and `apply_blueprint_on`, while `CompanyPersistence::update_for_user` (`src/adapters/persistence/company.rs:L291-L305`) executes a single-statement `UPDATE companies ... WHERE id = $6 AND user_id = $7`. `FOR NO KEY UPDATE` strictly conflicts with `UPDATE companies`, with zero deadlock cycle because `update_for_user` locks only the `companies` row. (Note: D1.1 calls the lock `FOR UPDATE`; it is `FOR NO KEY UPDATE`, which still provides strict serialization.)
- **D1.1 `plan_on` coverage:** Confirmed `provisioning_blueprint_tools::plan_on` serves `plan_blueprint`, `proposal_refusal_on`, and `review_on`.
- **D1.5 `version_number` source:** Confirmed `workflow_versions.draft_revision` is the displayed revision number across workflow UI/routes (`src/adapters/http/pages/workflow_authoring/versions.rs:L178`).

### Findings

#### F1 (CRITICAL — Security Bypass): Transitive child workflows (`workflow.call` / `flow.repeat`) bypass `local_agent.run`, `invoked_agents` guardrails, and audit callouts
- **Evidence:**
  - `src/adapters/persistence/workflow/child_publication.rs:L56-L84` captures any non-archived published `workflow_versions` row in the company for both `workflow.call` and `flow.repeat` (`parsed.controls.values()`), without filtering out `owner_agent_id IS NOT NULL` (e.g. Agent Builder's own autonomous workflow) or human-published workflows containing `local_agent.run` or out-of-subtree/provisioning agents.
  - `compile_bundle` (`src/application/workflow/lifecycle/definitions.rs:L305-L324`) checks only the root `bundle.compiled().graph().definition().steps` against `refused_kinds`.
  - D1.3 and D1.4 inspect only the root workflow's own `definition.steps` / `agent_reference_uses`, omitting `bundle.children()`.
- **Impact:** An agent-authored procedure can pin an existing published child workflow via `workflow.call` or `flow.repeat` and execute `local_agent.run`, invoke Builder (`SelfChange`), invoke an agent holding provisioning tools (`ProvisioningGrant`), invoke an agent outside `own_unit` (`OutsideRunUnit`), or hide side effects from `ProcedureAuditSummary` / 03A decision-page callouts.
- **Required revision:**
  - Walk `bundle` and all transitive `bundle.children()` (visiting each `version_id` once, matching `PublishedBundle::frozen_agent_ids` in `src/application/workflow/publication/mod.rs:L78-L95` and `bundle_role_requirements` in `src/application/workflow/roles.rs:L90-L104`) when:
    1. Enforcing agent-only refused step kinds (`local_agent.run`) during `compile_bundle` for `agent_origin == true` (reporting the diagnostic at the pinning `workflow.call` / `flow.repeat` step path if a transitive child uses an agent-refused kind).
    2. Extracting `ProcedureAuditSummary` (`step_kinds`, `invoked_agents`, `outbound_messages`, `desk_calls`, `child_workflows` — covering both `workflow.call` and `flow.repeat`) so `agent_rules::check` enforces `SelfChange`, `ProvisioningGrant`, and `OutsideRunUnit` across the full transitive closure and 03A callouts reflect child side effects.

#### F2 (CRITICAL — Security Bypass): Role-based `ModelStep` (`with.role` on `agent.run` / `ai.classify` / `decision.agent`) bypasses `invoked_agents` and all three agent guardrails
- **Evidence:**
  - `src/application/workflow/registry/roles.rs:L5-L39` allows any `ModelStep` (`agent.run`, `ai.classify`, `decision.agent`) to select an agent by `role: { literal: "lead" | "reviewer" | "sponsor" }` instead of `agent`.
  - `src/application/workflow/publication/capabilities.rs:L109-L112` explicitly skips role-based steps (`continue`), so `agent_reference_uses` and `bundle.snapshots().agents` contain **zero** entries for them.
  - At runtime (`src/application/workflow/roles.rs:L106`) and in `plan/bindings.rs:L646-L741`, `resolve_role` walks UP the desk's ancestor chain to `root` to pick the nearest agent holder — which can be Agent Builder, an agent with provisioning tools, or an agent placed in an ancestor unit above `own_unit`.
- **Impact:** An agent-authored procedure using `agent.run` with `with.role: { literal: "lead" }` completely bypasses `SelfChange`, `ProvisioningGrant`, and `OutsideRunUnit`.
- **Required revision:** Close this vector explicitly in D1.3/D1.4 using one of:
  - **Option A (recommended — airtight across future rebinds/role changes):** For `Origin::Agent`, refuse any `RoleRequirement` with `need == RoleNeed::Agent` (`RoleUseMode::Tools` / `RoleUseMode::ModelOnly`) on a created/updated procedure (including transitive children), while continuing to allow `RoleNeed::People` (`decision.human` reviewers). Because role holders can change or resolve to ancestors above `own_unit` when bound later, requiring explicit `agent` keys on agent-authored model steps prevents both immediate and delayed bypasses.
  - **Option B (if role-based model steps must be supported):** Enrich role-holder inputs with `agent_id`, `has_provisioning_tool`, and `home_unit`, require every `RoleNeed::Agent` in an agent procedure to resolve at a unit at/below `own_unit` (never an ancestor above `own_unit`) to a holder that is neither in `selected_agents` nor holding provisioning tools, and refuse unbound procedures with `RoleNeed::Agent`.

#### F3 (HIGH): `compile_bundle` refused-step reason separation & complete `agent_origin` plumbing
- **Evidence:**
  - D1.2 proposes `AGENT_REFUSED_WITHOUT_MEMORY = &["memory.load", "memory.save", "local_agent.run"]` with a single `RefusedStepReason` flag/enum. If a flat slice and single reason are passed to `compile_bundle`, then `memory.load` / `memory.save` in an agent blueprint on a no-memory deployment will get `"not available to an agent's blueprint"` instead of `"not available in this deployment"`.
  - Every compile/publish call site must receive the structured policy: `blueprint_plan::Scope` (`plan_on`, `blueprint_apply::planned_on`, `blueprint::plan_inputs`) AND `CarriedWrite` (`blueprint_apply/procedures.rs::create` and `update` -> `publish_procedure_on`).
- **Required revision:** Pass a structured `RefusedStepKinds { deployment: &'static [&'static str], agent_only: &'static [&'static str] }` (or equivalent two-slice struct) into `compile_bundle`, `Scope`, and `CarriedWrite` so deployment-refused kinds always emit `"Step kind {k} is not available in this deployment"` and `agent_only` kinds (`&["local_agent.run"]` when `agent_origin == true`, `&[]` when `false`) always emit `"Step kind {k} is not available to an agent's blueprint"`.

#### F4 (HIGH): Redundant/weaker `active_binding_units` AND missing `PlanInputs.chains` for `procedures[].managing_units`
- **Evidence:**
  - `blueprint_bindings::managing_units` (`src/adapters/persistence/blueprint_bindings.rs:L462-L495`) ALREADY queries all active bindings of `definition` across the entire company, mapping company-wide bindings (`channel_id IS NULL`) to `root.id` via `COALESCE(channel.department_id, root.id)`, and falling back to `definition.managing_department_id` when there are no active bindings. `plan/procedures.rs:L197-L208` ALREADY refuses with `RefusalCode::OutsideTarget` at `.id` whenever `!live.managing_units.iter().all(|u| self.index.inside_target(*u))`.
  - D1.4's proposed separate `active_binding_units` using an inner `JOIN channels` with `thread_id IS NULL` would actually drop company-wide active bindings (`channel_id IS NULL`) and duplicate `managing_units`.
  - **Latent bug in `blueprint_plan::read` (`src/adapters/persistence/blueprint_plan.rs:L78-L91`):** `chains_read` is queried from `chain_starts(&units, &agents, &skills, &channels)` *before* `workflows(...)` loads `procedures`. Therefore, `PlanInputs.chains` does **not** contain ancestor chains for `procedures[].managing_units`. If an updated procedure has an active binding on a child unit *inside* the target subtree that was not explicitly listed in `blueprint.unit`, `self.index.inside_target(unit)` (`plan/mod.rs:L476-L480`) returns `false` — causing a false `RefusalCode::OutsideTarget` refusal.
- **Required revision:** Keep `live.managing_units` as the single authoritative check for `OutsideTarget` (do not add a weaker inner-join `active_binding_units`), AND in `blueprint_plan::read`, after `workflows(...)` returns, fetch missing ancestor chains for every `DepartmentId` in `procedures[].managing_units` (and `InvokedExistingAgent.home_unit`) and append them to `PlanInputs.chains`.

#### F5 (HIGH): `desk_calls` assembly mismatch for blueprint-created/updated agents, draft-vs-published tool check, and `existing.home_unit` edge cases
- **Evidence:**
  - `channel.call` is an `AgentBuiltinTool` (`src/application/workflow/channel_call.rs:L1-L2`), not a step built-in in `step_builtins::dependencies` (`src/adapters/persistence/workflow/step_builtins.rs:L27-L40`).
  - D1.3 states `carried_procedure_on` (inside SQL read `blueprint_plan.rs`) will record `desk_calls` for agents created in this blueprint with `AgentBuiltinTool::ChannelCall`. However, `carried_procedure_on` only receives `assumed: &BTreeSet<AgentKey>` (slugs), NOT the planned tool grants of `CreateAgent` / `UpdateAgent`! Thus `carried_procedure_on` cannot detect newly created or newly updated agents granted `AgentBuiltinTool::ChannelCall`.
  - For existing agents, checking only `agent_tool_bindings` (draft) can miss a provisioning or `channel.call` tool still live in the active published `agent_revisions` row (which is what runtime `agent.run` executes), and checking only `agent_revisions` can miss an unpublished draft grant.
  - D1.4 item 3 says to use "post-plan membership if moved/created in this plan, else `existing.home_unit`" — allowing a same-plan `AddMember` to treat an outside-`own_unit` existing agent as inside `own_unit`, and leaving `home_unit == None` (agent at root) unspecified.
- **Required revision:**
  1. For `InvokedExistingAgent` in SQL, compute `has_provisioning_tool` and `has_channel_call_tool` as true if present in **either** draft `agent_tool_bindings` **or** the agent's active published `agent_revisions`.
  2. Compute effective agent-via-`channel.call` `desk_calls` using both `existing.has_channel_call_tool` AND planned `CreateAgent`/`UpdateAgent` tools (either by passing stated agent builtin flags into `carried_procedures` or assembling final `desk_calls` in pure `plan`/`preview`).
  3. In `agent_rules::check`:
     - For `existing: Some(ex)`: check `ex.home_unit` directly (treating `None` as `index.root`, so `None` is inside `own_unit` iff `own_unit == index.root`); do not let a same-plan `AddMember` pull an outside-`own_unit` agent into scope.
     - For `existing: None`: verify the slug actually matches an `Operation::CreateAgent` in `steps` (whose creation unit is at/below `own_unit`), rather than assuming any `None` is valid.

#### F6 (HIGH): `live_desk_switches` with explicit `active: false`, and `PLAN_BLUEPRINT` output schema `additionalProperties: false`
- **Evidence:**
  - In `plan/bindings.rs:L387-L396`, an existing active binding (`live.active == true`) updated with `spec.active == Some(false)` emits `SetBindingActive { active: false }`, pausing the desk in the same apply. Recording a `LiveDeskSwitch` whenever `live.active && changes.version.is_some()` (as D1.5 currently states) would falsely report a live switch for a desk being paused.
  - In `src/application/workflow/provisioning_blueprint.rs:L277-L288`, `PLAN_BLUEPRINT`'s tool output schema specifies `"additionalProperties": false` with fixed top-level keys (`plan_digest`, `document_digest`, `operations`, `refusals`, `cost`, `max_cost`, `truncated`), and `plan_result` (`L163-L194`) copies only those keys. Adding a top-level `live_desk_switches` key to `plan_result` without changing the frozen tool schema would violate output validation, while changing `schemas(PLAN_BLUEPRINT)` alters the frozen tool contract hash.
- **Required revision:**
  1. Record a `LiveDeskSwitch` only when `live.active && spec.active != Some(false) && changes.version.is_some()`.
  2. Keep `ChangePlan.live_desk_switches` (and `Preview.live_desk_switches` for the HTTP preview / 03A decision page) and surface the live-desk switch warning in `preview::callouts` on the `UpdateBinding` operation so `plan_blueprint`'s `operations[].callouts` reports the desk name and version left without breaking `PLAN_BLUEPRINT`'s `additionalProperties: false` schema.

#### F7 (MEDIUM): Per-apply cap ordering/double-counting, prompt `"channel"` test guard, and `workflow_grammar` filtering
- **Evidence:**
  - `Planner::disposition(&self, spec)` (`src/application/blueprint/plan/procedures.rs:L85, L107`) is called **twice** per procedure (`carry_procedures` and `procedure`). Counting `MAX_AGENT_PROCEDURES` inside `disposition` would double-count; it must be tracked once during `procedure()`.
  - Checking `MAX_AGENT_PROCEDURE_BYTES` only after `carried.compiled` succeeds would report `blueprint.invalid` instead of `RefusalCode::TooLarge` on an oversized broken YAML, and checking only `spec.source` would miss a source expanded past 16 KiB by `workflow_id` rebasing. Check `spec.source.len().max(carried.source.len()) > MAX_AGENT_PROCEDURE_BYTES` before consulting `carried.compiled` (after the unchanged check for existing procedures), and skip compiling carried procedures in `blueprint_plan::carried_procedures` when `scope.agent_origin && !allow_agent_procedures`.
  - `desk_wording_agent_builder_prompt_says_desk` (`src/application/use_cases/builtin_agent_library.rs:L190-L194`) asserts `!prompt.replace(CREATE_AGENT, "").to_lowercase().contains("channel")`. Ensure new `AGENT_BUILDER_PROMPT` prose never contains `"channel"` (use `"desk"`).
  - Ensure `available.workflow_grammar` filters out both `"local_agent.run"` and `deployment.refused_kinds()` dynamically (so e.g. `memory.load`/`memory.save` are omitted on deployments without memory).

---

## `BW-P02-D1-R2-N1` — Architecture Re-Review (`BW-P02-D1` Revision 2)

- **Reviewed proposal:** `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p02/docs/TASK.md` (Revision 2, D1.1–D1.6)
- **Verified workspace base:** `0bbaa083386b44b86f130d4683e46b4d4d2232a5` (pre-implementation; no `p02` source edits).
- **Verdict:** **PASS** — cleared to begin `BW-P02-B1` implementation.

### Resolution Audit (F1–F7)
- **F1 (Resolved):** D1.2 and D1.3 now walk `bundle` and all transitive `bundle.children()` (visited once per `VersionId`) for both `agent_only` refused step kinds (`local_agent.run`) and `ProcedureAuditSummary` (`step_kinds`, `invoked_agents` including `owner_agent_id` of any called child workflow, `outbound_messages`, `desk_calls`, `http_operations`/`mcp_operations`, `child_workflows`, `has_human_gate`).
- **F2 (Resolved):** D1.3/D1.4 adopt Option A — refusing `uses_agent_role` (`RoleNeed::Agent` across root and transitive children) with `RefusalCode::Invalid` while keeping `RoleNeed::People` (`decision.human` reviewers) allowed.
- **F3 (Resolved):** D1.2 specifies structured `RefusedStepKinds { deployment, agent_only }` wired through `compile_bundle`, `blueprint_plan::Scope`, `plan_on`, `planned_on`, `blueprint::plan_inputs`, and `CarriedWrite` (`blueprint_apply/procedures.rs::create` and `update`), preserving distinct deployment vs agent-blueprint error messages.
- **F4 (Resolved):** D1.4 reuses existing `live.managing_units` (preserving company-wide `channel_id IS NULL` bindings via `COALESCE(channel.department_id, root.id)`) and loads missing ancestor chains in `blueprint_plan::read` for both `procedures[].managing_units` and `InvokedExistingAgent.home_unit`.
- **F5 (Resolved):** D1.3/D1.4 enforce dual draft + published tool checks for `has_provisioning_tool` and `has_channel_call_tool`, merge planned `CreateAgent`/`UpdateAgent` `ChannelCall` grants via `effective_desk_calls(audit, steps)` in pure `plan`/`preview`, treat `existing.home_unit == None` as `root_unit_id`, block same-plan `AddMember` smuggling of outside-`own_unit` existing agents, and require `existing: None` invoked slugs to match an `Operation::CreateAgent` in `steps`.
- **F6 (Resolved):** D1.5 gates `LiveDeskSwitch` on `live.active && spec.active != Some(false) && changes.version.is_some()` and preserves `PLAN_BLUEPRINT`'s `additionalProperties: false` schema by surfacing live-desk switches via `preview::callouts` on `Operation::UpdateBinding`.
- **F7 (Resolved):** D1.1/D1.4/D1.6 check `spec.source.len().max(carried.source.len()) > MAX_AGENT_PROCEDURE_BYTES` after unchanged check and before `carried.compiled`, count `MAX_AGENT_PROCEDURES` once in `Planner::procedure`, short-circuit `carried_procedures` compilation when `scope.agent_origin && !allow_agent_procedures`, enforce the `"channel"` word guard on `AGENT_BUILDER_PROMPT`, and filter both `"local_agent.run"` and `deployment.refused_kinds()` out of `available.workflow_grammar`.

### Non-Blocking Implementation Note
- **Published agent tool lookup (D1.3 line 67):** Note that `bundle.snapshots().agents` stores `AgentReference { company_id, agent_id, key, uses }` (`src/adapters/persistence/workflow/agent_publication.rs:L95-L100`), not `ResolvedAgent` tools. During `BW-P02-B1`, read the published-tool side of the dual check in SQL from the agent's latest published `agent_revisions` (`content` JSON / `agent_binding_grants` joined to `agent_tool_bindings`) alongside draft `agent_tool_bindings`.

---

## `BW-P02-B1-R1-N1` — Independent Implementation Review (`BW-P02-B1-R1`)

- **Verified frozen snapshot digest:** `25eb8fbfcad571da520444f59bbdb56a4f15a9836fb5b2c97b6f85df5b64af2a` (base `0bbaa083386b44b86f130d4683e46b4d4d2232a5`; matches `BW-P02-B1-R1.evidence.json`).
- **Verified evidence manifest & log checksums:**
  - `logs/p02-build-checks.txt` (`sha256: fff2de4a27965ceb336b9e6efa88dcea1306fea303805646485ef698ae15186b`) — `fmt`, `git diff --check`, `source_modules` (8/8), `clippy --all-targets -D warnings`, `sqlx prepare --check`.
  - `logs/p02-focused-tests.txt` (`sha256: 7bd2c4a01ab7e2cc59419ead63875f19b47a404ee0f84eae9003e1dd1d4672d2`) — 6/6 Phase `p02` focused tests + 83/83 affected regression tests.
- **Verdict:** **FAIL** — resolve `B1-F1` (High) and `B1-F2` (Medium) before acceptance.

### Verified Implementation Areas
- **02A Toggle unlock & compiler refusal (`definitions.rs`, `blueprint_plan.rs`, `blueprint_apply/{mod,procedures}.rs`, `provisioning_blueprint.rs`, `provisioning_blueprint_tools.rs`):** `RefusedStepKinds { deployment, agent_only }` is wired through all compile and publish paths (`plan_on`, `planned_on`, `blueprint::plan_inputs`, `blueprint_apply/procedures.rs::create` & `update`). Root and transitive `bundle.children()` are checked for `local_agent.run` with distinct deployment vs agent-blueprint messages; `agent_origin && !allow_agent_procedures` short-circuits carried compile and returns `RefusalCode::ProcedureSource`.
- **02A `ProcedureAuditSummary` & `agent_rules` (`provisioning_blueprint.rs`, `agent_rules.rs`, `procedures.rs`, `preview.rs`):** Transitive child traversal covers `step_kinds`, `invoked_agents` (including `params` enum agent selectors and child `owner_agent_id`), `agent_role_steps` (`RoleNeed::Agent`), `outbound_messages`, `desk_calls`, `http_operations`, `mcp_operations`, `child_workflows`, and `has_human_gate`. Dual draft (`agent_draft_bindings`) + latest published (`agent_revision_bindings` + `agent_revisions`) SQL lookup decodes snake_case `AgentBuiltinTool` accurately; `preview::effective_desk_calls` merges same-blueprint `CreateAgent`/`UpdateAgent` `ChannelCall` grants; missing ancestor chains for `procedures[].managing_units` and `InvokedExistingAgent.home_unit` are loaded into `PlanInputs.chains`; per-apply byte (>16 KiB raw/rebased before compile) and count (>4 in `Planner::procedure`) caps are enforced.
- **02B Paused bindings & live-desk switches (`plan/bindings.rs`, `blueprint_bindings.rs`, `preview.rs`, `provisioning_blueprint_review.rs`):** New bindings to agent-published procedures default `active: false` and refuse explicit `active: true` with `RefusalCode::AgentActivation` at `{at}.active`; paused bindings refuse `active: true`; live bindings stay active and record `LiveDeskSwitch` only when `live.active && spec.active != Some(false) && changes.version.is_some()`, surfaced via `preview::callouts_for_plan` without violating `PLAN_BLUEPRINT`'s `additionalProperties: false` schema. Person plans and unchanged-procedure agent plans keep existing defaults.
- **02C Prompt contract (`builtin_agent_library.rs`):** All required clauses added without breaking `agent_builder_is_granted_the_provisioning_tools_and_told_their_rules` or `desk_wording_agent_builder_prompt_says_desk` (no `"channel"` in prompt prose).

### Findings

#### B1-F1 (HIGH — Blocking): `available.workflow_grammar` emits invalid Workflow YAML v1 syntax for `http.request`, `agent.run`, and `routes.choices`
- **Location:** `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs` (`available_on`, `"workflow_grammar"` JSON object, `step_inputs` and `routes`).
- **Observed code:**
  - `"http.request": "{connection: {literal: <slot>}, operation: {literal: <op>}, input: <expr>}"`
  - `"agent.run": "{agent: {literal: <agent_slug>}, prompt: <expr>}"`
  - `"routes.choices": "{choices: [{when: <choice>, to: \"<next_step_id>\" | \"$end\"}]}"`
- **Actual Workflow YAML v1 compiler contracts (`src/application/workflow/registry/{actions.rs,families.rs,examples.rs}`):**
  1. `http.request` (`actions.rs:L79-L80`, `examples.rs:L119`) requires `connection`, `method` (`"GET"|"HEAD"|"POST"|"PUT"|"PATCH"|"DELETE"|"OPTIONS"`), and `path` (optional `headers`, `body`) — it does **not** accept `operation` or `input`.
  2. `agent.run` (`families.rs:L95-L98`, `examples.rs:L102`) requires `agent`, `context`, and `output_schema` — it does **not** accept `prompt`.
  3. `routes.choices` (`families.rs:L124`, `examples.rs:L27`) is a mapping `{choices: {<choice>: "<next_step_id>" | "$end"}}` — **not** an array of `{when, to}` objects.
- **Impact:** Violates `02-agent-procedure-guardrails-and-paused-bindings.md` Batch 02C (grammar must help Builder produce valid YAML in minimal iterations) and `AGENTS.md` (*"Production documentation and examples must name configuration keys the application actually reads"*). Any real model following `available.workflow_grammar` will emit uncompilable YAML for every `http.request`, `agent.run`, and `decision.*` step.
- **Required fix:** Update `step_inputs` and `routes.choices` in `available_on` to match the real v1 compiler contracts above, and add explicit assertions in `builder_authored_procedure_runtime_reads_grammar_fixes_compile_and_executes` checking those documented keys (`method`/`path`, `context`/`output_schema`, map form for `routes.choices`).

#### B1-F2 (MEDIUM): `blueprint_agent_procedure_rules_competing_toggle_off_races_apply` does not guarantee exercising the post-plan toggle-off refusal path on every run
- **Location:** `src/adapters/persistence/builder_workflow_tests.rs:L1099-L1218`.
- **Observed behavior:** The test runs `toggle_task` and `apply_task` behind a `Barrier::new(2)` and accepts either `Ok(_)` (apply won the lock -> `(1, 1)`) or `Err(ApplyRefusal::Refused(ProcedureSource))` (toggle-off won -> `(0, 0)`). While this validates concurrent atomicity, whenever `apply_task` wins the lock race, the refusal-inside-locked-apply-with-zero-writes assertion (`02-agent-procedure-guardrails-and-paused-bindings.md:L92-L93`) is not executed at all on that run.
- **Required fix:** Keep the `Barrier::new(2)` live race assertion AND add a deterministic companion check in the same test: plan a carried procedure while `allow_agent_procedures = true`, toggle `allow_agent_procedures = false`, then call `apply` with the pre-planned `plan_digest` and assert `Err(ApplyRefusal::Refused)` containing `RefusalCode::ProcedureSource` with `(0, 0)` procedure/desk rows written.

---

## `BW-P02-B1-R2-N1` — Independent Implementation Re-Review (`BW-P02-B1-R2`)

- **Verified frozen snapshot digest:** `3f756790f2e047862ea2defb1f1b7fe1cbde89e9bbb6c82f99870fa8cbeabf3c` (base `0bbaa083386b44b86f130d4683e46b4d4d2232a5`; matches `BW-P02-B1-R2.evidence.json`).
- **Verified evidence manifest & log checksums:**
  - `logs/p02-r2-build-checks.txt` (`sha256: 3ef8261e087d6eeff6d86735c2d8371911121c88441af82c0e7b7a4c7556f4c6`) — `fmt`, `git diff --check`, `clippy --all-targets -D warnings`, `sqlx prepare --check`.
  - `logs/p02-r2-focused-tests.txt` (`sha256: 1d3b615017c08d46919609ff33e853bfb7a6c1fb6df95ba93936097b21ddc065`) — 6/6 focused Phase `p02` tests + 83/83 affected regression tests PASS.
- **Verdict:** **PASS** — Phase `p02` accepted.

### Resolution Verification (`B1-F1`, `B1-F2`)
- **B1-F1 (Resolved):** `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs:L571-L620` now emits exact Workflow YAML v1 compiler contracts in `available.workflow_grammar` (`required_top_level_fields`, `http.request` with `method`/`path`/`headers?`/`body?`, `agent.run` with `context`/`output_schema`, `routes.choices` map `{choices: {<choice>: "<next_step_id>" | "$end"}}`). `builder_authored_procedure_runtime_reads_grammar_fixes_compile_and_executes` (`blueprint_tool_runtime_tests.rs:L2231-L2249`) asserts these exact keys and the absence of the old invalid keys.
- **B1-F2 (Resolved):** `blueprint_agent_procedure_rules_competing_toggle_off_races_apply` (`builder_workflow_tests.rs:L1219-L1293`) keeps the live `Barrier::new(2)` competing race and adds a deterministic post-plan toggle-off check asserting `Err(ApplyRefusal::Refused)` containing `RefusalCode::ProcedureSource` with `(0, 0)` procedure/desk rows written.
