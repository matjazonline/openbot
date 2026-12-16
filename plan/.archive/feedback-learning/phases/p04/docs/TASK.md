# Phase `p04` — Versioned skills on every layer (`04-versioned-skills-on-every-layer.md`)

- **Plan:** `plan/feedback-learning/04-versioned-skills-on-every-layer.md`
- **Coordination snapshot:** `plan/feedback-learning/phases/p04/docs/logs/FBL-P04-B1-G1-coord-r4.md` (COORDINATION rev 4)
- **Active batch:** `FBL-P04-B1` (Architecture Gate `FBL-P04-B1-G1` Round 2 — incorporates all findings `FBL-P04-G1-F1`..`F6` and non-blocking notes)
- **Reviewer model:** Gemini 4 Neon (High) fallback via `invoke_subagent` (`agy usage --json` at `2026-12-14T21:26Z`: `3p-weekly = 0%`, `3p-5h = disabled`).

## Goal & Acceptance Criteria

Deliver versioned skills (`skill_revisions`) and layer-attached skills (`layer_skills` across department, desk, and workflow step layers) with inline vs on-demand (`read_skill`) preparation, frozen `PREPARED_AGENT_VERSION = 11`, and full UI/API/step-record views:

1. Each skill edit writes an immutable revision with an author (`CreationProvenance::user(actor)`), a diff against any other revision, and linear restore (`restored_from_id`). Concurrent edits using the same `expected_revision_id` return `409 Conflict`.
2. Agent publication pins `skill_revision_id` in `agent_revision_skills` and `SkillSnapshot.revision_id`; live skill edits do not alter an already-published agent revision until republished.
3. Layer skills (`department`, `desk`, `step`) are instructions-only (`skill.tools_on_layer` refused on attach AND on revision edit/restore/blueprint apply), unit-checked via `unit_reaches` (withheld with `skill.unit_unavailable` when unreachable, plus non-blocking attach warning on workflow steps bound to desks in other departments), and capped at `4096` bytes total for `ai.classify`/`decision.agent` steps (`skill.too_large_for_step` enforced at attach, revision edit/restore/blueprint apply, workflow publish, and preparation).
4. Step preparation merges agent + department (root→leaf) + desk + step skills, deduplicating by `skill_id` keeping the most specific layer; renders inline when `<= 8192` bytes (`INLINE_SKILL_BYTES`), or on demand with built-in `read_skill` (zero-DB frozen dispatch in `rig/workflow.rs`, documented in `docs/workflow-language-v1.md`) on `agent.run` when `> 8192` bytes.
5. `PREPARED_AGENT_VERSION` bumps `10 -> 11` across Rust and SQL readers (`agent_history_checkpoint_matches`, `agent_history_preparation_valid`) and step records display exact skill revision IDs/numbers, layers, and withheld entries (scoped inside `unrestricted_step_body`).
6. Company skills page shows revision history (author + source), diff (`diff_block`), restore, and access-scoped "Where used" (layer attachments + live agent revisions, with unmanaged references collapsed to an aggregate count); department workspace, desk settings, and workflow authoring support attach, reorder (`0..=7`), and detach next to learnings.

## Planned Architecture (`FBL-P04-B1-G1` Round 2)

### 1. Schema & Triggers (`migrations/20260817000000_init_schema.sql`)

- **`public.skill_revisions`**:
  - `id uuid PRIMARY KEY`, `company_id uuid REFERENCES public.companies(id) ON DELETE CASCADE`, `skill_id uuid NOT NULL REFERENCES public.skills(id) ON DELETE CASCADE`, `number integer NOT NULL CHECK (number >= 1)`, `name`, `description`, `instructions`, `files`, `required_tools` (exact same CHECKs as `skills` previously carried), `created_by jsonb NOT NULL` (same provenance CHECK), `decision_id uuid` (`CHECK (decision_id IS NULL OR company_id IS NOT NULL)`), `restored_from_id uuid` (`CHECK (restored_from_id IS NULL OR restored_from_id <> id)`), `created_at timestamptz NOT NULL DEFAULT clock_timestamp()`.
  - `UNIQUE (skill_id, number)`, `UNIQUE (skill_id, id)`.
  - `FOREIGN KEY (company_id, skill_id) REFERENCES public.skills(company_id, id) ON DELETE CASCADE`.
  - `FOREIGN KEY (company_id, decision_id) REFERENCES public.workflow_decisions(company_id, id)` (`ON DELETE NO ACTION`, guarded in `src/adapters/persistence/workflow/storage_retention_eligible.sql`).
  - `FOREIGN KEY (skill_id, restored_from_id) REFERENCES public.skill_revisions(skill_id, id)`.
  - `BEFORE UPDATE` trigger: unconditionally refuses `UPDATE` (`ERRCODE = '23514'`, `'skill revisions are immutable'`).
  - `BEFORE DELETE` trigger (`FBL-P04-G1-F5`): allows deletion ONLY when `NOT EXISTS (SELECT 1 FROM public.skills WHERE id = OLD.skill_id)` (matching `guard_agent_revision_member`); direct `DELETE FROM skill_revisions` while the parent skill exists is refused (`ERRCODE = '23514'`, `'skill revisions are immutable'`).
  - `BEFORE INSERT` trigger: verifies `NEW.company_id IS NOT DISTINCT FROM skill.company_id`, verifies `NEW.number = COALESCE(max(number), 0) + 1` per `skill_id`, and refuses `cardinality(NEW.required_tools) > 0` when `NEW.company_id IS NOT NULL` and any `layer_skills` row exists for `(NEW.company_id, NEW.skill_id)` (`ERRCODE = '23514'`, `'skill.tools_on_layer'`).
- **`public.skills`**:
  - Retains `id`, `company_id`, `unit_id`, `slug`, `created_by`, `created_at`, `updated_at`.
  - Drops `name`, `description`, `instructions`, `files`, `required_tools`.
  - Gains `current_revision_id uuid NOT NULL` with `FOREIGN KEY (id, current_revision_id) REFERENCES public.skill_revisions(skill_id, id) DEFERRABLE INITIALLY DEFERRED`.
  - `BEFORE UPDATE OF current_revision_id` trigger: refuses moving `current_revision_id` to a revision with `cardinality(required_tools) > 0` while the skill has any `layer_skills` row (`skill.tools_on_layer`).
- **`public.agent_revision_skills`**:
  - Gains `skill_revision_id uuid NOT NULL`.
  - Index `(company_id, skill_id, skill_revision_id)`.
  - `check_agent_revision_members()` validates `(assignment_id, skill_id, skill_revision_id)` against `agent_revisions.content::jsonb -> 'skills'` (`item->'skill'->'revision_id'`) AND checks that every `(company_id, skill_id, skill_revision_id)` exists in `public.skill_revisions` at INSERT time.
  - Because `agent_revision_skills` is immutable (`agent_revision_skill_immutable`) and `DELETE FROM skills` must preserve historical `agent_revision_skills` (tested by `autonomous_agent_storage_skill_delete_preserves_history_and_cannot_revive_assignment`), `skill_revision_id` has no cascade/set-null FK to `skill_revisions`; liveness flows through `agent_skill_assignments.live_skill_id`.
- **`public.agent_capability_bindings` alias reservation (`FBL-P04-G1-F1`)**:
  - Add `'read_skill'` to `agent_binding_reserved_alias` in `migrations/20260817000000_init_schema.sql` while keeping `'read_skill'` EXCLUDED from `agent_binding_target_shape`, so neither builtin nor HTTP/MCP/workflow bindings can ever claim alias `'read_skill'`.
- **`public.layer_skills`**:
  - `id uuid PRIMARY KEY`, `company_id uuid NOT NULL REFERENCES public.companies(id) ON DELETE CASCADE`, `skill_id uuid NOT NULL`, `layer text NOT NULL CHECK (layer IN ('department', 'desk', 'step'))`, `department_id uuid`, `channel_id uuid`, `workflow_id uuid`, `step_key text`, `position smallint NOT NULL CHECK (position BETWEEN 0 AND 7)`, `created_by jsonb NOT NULL`, `created_at timestamptz NOT NULL DEFAULT clock_timestamp()`.
  - Target shape CHECK ensures exactly the matching target columns are non-null (and `step_key` non-blank, `<= 128` bytes).
  - Composite FKs with `ON DELETE CASCADE` to `skills(company_id, id)`, `departments(company_id, id)`, `channels(company_id, id)`, `workflow_definitions(company_id, id)`.
  - Uniqueness via `UNIQUE NULLS NOT DISTINCT (company_id, layer, department_id, channel_id, workflow_id, step_key, skill_id)` and `UNIQUE NULLS NOT DISTINCT (company_id, layer, department_id, channel_id, workflow_id, step_key, position) DEFERRABLE INITIALLY DEFERRED`.
  - `BEFORE INSERT OR UPDATE` trigger: checks `channels.kind = 'desk'` for `layer = 'desk'`, and checks the skill's current revision has `cardinality(required_tools) = 0` (`skill.tools_on_layer`).
- **Retention (`src/adapters/persistence/workflow/storage_retention_eligible.sql`)**:
  - Excludes run trees whose `workflow_decisions` are referenced by `skill_revisions.decision_id`.

### 2. Lock Order, Author Provenance, Optimistic Concurrency & Layer Constraints

All company-scoped skill revision and layer-skill writes follow the repository's global lock hierarchy:
`users FOR SHARE` -> `companies FOR NO KEY UPDATE` -> target owner (`departments ORDER BY id FOR UPDATE` -> `channels FOR UPDATE` / `workflow_definitions FOR UPDATE`) -> `skills ORDER BY id FOR UPDATE` -> `layer_skills` -> `skill_revisions`.

- **Author provenance & atomic authorization (`FBL-P04-G1-F5`):**
  - `SkillManagementPersistence::update_company` and `restore_company` accept `actor: Uuid` and `expected_revision_id: Uuid`, open a single transaction via `workflow::management::begin`, lock `skills FOR UPDATE`, re-verify `management_role_on(..., ManagementTarget::Unit(skill.unit_id))`, verify `skill.current_revision_id == expected_revision_id` (else `AppError::Conflict`), and stamp `CreationProvenance::user(actor)` on the new revision (never `None`).
  - `update_library` appends an immutable revision (`number + 1`) and advances `current_revision_id` (preserving `skill_bundle_copy_concurrency_tests.rs`). Library skills start at revision 1; `copy_library_to_company` copies the library skill's current revision into the company skill's revision 1.
  - `blueprint_apply/skills.rs` carries `current_revision_id` in `SkillRecord` / `LiveSkill`, passes `expected_revision_id` and `CreationProvenance::user(context.actor().user_id())` to `update_company_skill_on`.
- **Shared revision constraint helper (`FBL-P04-G1-F4`):**
  - All three company revision write paths (`update_company`, `restore_company`, AND `update_company_skill_on`) execute one shared helper `check_revision_layer_constraints_on(tx, company, skill_id, &required_tools, instructions.len())`:
    1. `skill.tools_on_layer`: if `!required_tools.is_empty()` and any `layer_skills` row exists for `(company, skill_id)` -> `AppError::BadRequest("skill.tools_on_layer: ...")`.
    2. `skill.too_large_for_step`: for every `(workflow_id, step_key)` in `layer_skills` where `layer = 'step'` and `skill_id = $id`, inspect `workflow_definitions.source` AND ALL `workflow_versions.source` rows of `workflow_id`; if `step_key` is `ai.classify` or `decision.agent` in ANY of them and `sum(other attached step skills' current revision octet_length(instructions)) + new_instructions.len() > 4096` -> `AppError::BadRequest("skill.too_large_for_step: ...")`.
- **Layer skill attach/reorder/detach (`FBL-P04-G1-F3`, `FBL-P04-G1-F4`):**
  - Refuse attach/reorder/detach on archived departments, desks in archived departments, or archived workflows (mirroring `learning/writes.rs:292-350`).
  - **Attach-time cross-unit visibility (`FBL-P04-G1-F3`):** Require `skill.company_id = company_id` AND (`unit_reaches(company_id, target_scope_dept, skill.unit_id)` OR `unit_management_role(actor, company_id, skill.unit_id) IS NOT NULL`), where `target_scope_dept` is `department_id` (department layer), `channel.department_id` (desk layer), or `COALESCE(workflow.managing_department_id, root_dept)` (step layer). The attach skill picker uses the same eligibility predicate so managers cannot probe or leak sibling-department skill metadata.
  - **Position compaction (`FBL-P04-G1-F4`):** Under the target owner lock, `attach_layer_skill` compacts existing positions to `0..count-1` and inserts at `count` (refusing if `count >= 8`, never using `MAX(position) + 1`), so cascade deletes on `skills` can never cause a position gap lockout. `detach_layer_skill` compacts remaining positions to `0..count-1`. `reorder_layer_skills` updates positions in-place leveraging the `DEFERRABLE` position uniqueness constraint.
  - **Step attach 4 KiB cap & warning:** `attach_layer_skill` on `step` checks `workflow_definitions.source` + ALL `workflow_versions.source` for `(workflow_id, step_key)` as `ai.classify`/`decision.agent` (`skill.too_large_for_step`), and returns non-blocking warnings naming any active `workflow_bindings` desk whose department does not reach `skill.unit_id`.
  - **Workflow publish 4 KiB check:** `definitions.rs` version publication checks that no `ai.classify`/`decision.agent` step in the published version has attached `layer_skills` totaling `> 4096` bytes (`skill.too_large_for_step`).
- **Bundle replace multipart contract (`FBL-P04-G1-F5`):**
  - `bundles.rs::company_replace` parses multipart fields `"bundle"` AND required `"expected_revision_id"` (rejecting missing/unknown/duplicate fields; never substituting `existing.current_revision_id` server-side). `library_replace` continues accepting `"bundle"` (and optional `"expected_revision_id"`).

### 3. Preparation, `PREPARED_AGENT_VERSION = 11`, Inline vs On-Demand (`read_skill`)

- **Unambiguous skill identity (`FBL-P04-G1-F2`):**
  - `SkillSnapshot` (`src/application/agent/mod.rs`) adds `revision_id: Uuid` and `revision_number: i32` (preserving `SkillSnapshot.name: TypeName` which holds the unique `slug`, and adding `title: String` or `display_name: String` if desired while keeping `slug` as the canonical identifier).
  - `PreparedSkill` stores `{ skill_id, revision_id, revision_number, slug, name, description, instructions, layer }`.
  - Both inline preamble (`Skill <slug> (<layer>):\n<instructions>`) and on-demand preamble (`- <slug> (<layer>): <description>`) render the unique `slug` (matching existing `agent.rs:679` and guaranteeing unambiguous lookup).
  - `read_skill` takes `{"name": "<slug>"}` and looks up strictly by exact `slug` in `self.prepared.skills().items`.
- **`PreparedTool.origin` & `AgentBuiltinTool::ReadSkill` (`FBL-P04-G1-F1`):**
  - `PreparedTool.origin` becomes `Option<AgentToolOrigin>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`): `None` iff `AgentToolTarget::ReadSkill`, `Some(AgentToolOrigin)` for all agent-bound tools. Serialization for all agent-bound tools is unchanged; `validate_agent_action` rejects `origin.is_none()`.
  - `AgentBuiltinTool::ReadSkill` (wire name `"read_skill"`) is rejected by `AgentToolBinding::validate()` (cannot be manually bound; only injected by `PreparedAgent::with_skills`).
  - `src/application/workflow/exactness.rs` classifies `AgentToolTarget::ReadSkill` as `ToolAccounting::Configuration` (keeps `content_exact = true`), verified by `exactness_tests.rs`.
- **Idempotent `PreparedAgent::new` / `with_skills` / `preamble()` (`FBL-P04-G1-F1`):**
  - `PreparedAgent::new` initializes `self.skills` from `selection.skills()` for `AgentRun` (and empty `PreparedSkills::empty()` for `ModelOnly`).
  - `PreparedAgent::preamble()` renders skills SOLELY from `&self.skills` (never directly from `selection.skills()`).
  - `PreparedAgent::with_skills(skills)` validates `skills` against `self.step`, **strips any existing `AgentToolTarget::ReadSkill` from `self.tools`**, re-injects `read_skill` iff `self.step == ModelStep::AgentRun && skills.mode == SkillRenderMode::OnDemand`, and rebuilds `self.preamble`. This guarantees `candidate_on` -> `frozen::restore_on` produces identical JSON across `OnDemand <-> Inline` and `OnDemand -> OnDemand`.
- **Collection, unit reach anchor, rooms, deduplication (`FBL-P04-G1-F3`):**
  - `ModelStep::AgentRun`:
    - Start with agent's pinned `selection.skills()` (`layer = Agent`).
    - If `facts.channel_id` is a **desk** (`channels.kind = 'desk'`): reach anchor = `desk.department_id`; collect root-to-leaf department skills (`layer = Department`), then desk skills (`layer = Desk`), then step skills (`layer = Step`).
    - If `facts.channel_id` is a **room** (`channels.kind = 'room'`): collect **no** department or desk skills (matching `learning/practices.rs:86-97`); collect step skills (`layer = Step`) with reach anchor = `COALESCE(room.department_id, workflow.managing_department_id, root_dept)`.
    - If `facts.channel_id` is `None` (manual / scheduled / direct-address / agent-owned): collect step skills (`layer = Step`) with reach anchor = `COALESCE(workflow.managing_department_id, root_dept)`.
    - Each layer skill is checked via `public.unit_reaches(company_id, reach_anchor, skill.unit_id)`: ineligible rows are recorded in `withheld` with `reason = "skill.unit_unavailable"` (never dropping an eligible agent skill with the same `skill_id`). Eligible items are deduplicated by `skill_id` keeping the most specific layer (`step > desk > closer dept > ancestor dept > agent`).
  - `ModelStep::Classify | ModelStep::Decide`:
    - Collect **only step skills** with the same reach anchor (`COALESCE(channel.department_id, workflow.managing_department_id, root_dept)`), always `SkillRenderMode::Inline`, validated `total_bytes <= 4096` (`MAX_MODEL_ONLY_STEP_SKILL_BYTES`), never injecting `read_skill`.
- **Zero-DB `read_skill` dispatch (`src/adapters/harness/rig/workflow.rs`):**
  - Intercepts `AgentToolTarget::ReadSkill` directly against `self.prepared.skills().items` by exact `slug` without any DB query, returning `{skill_id, revision_id, revision_number, slug, name, layer, instructions}` (or a bounded tool error when unlisted), committed via `WorkflowCheckpointUpdate::InvocationResult` for identical replay after live edits.
- **SQL & Rust validators for `PREPARED_AGENT_VERSION = 11` (`FBL-P04-G1-F6`):**
  - Update `agent_history_checkpoint_matches` and `agent_history_preparation_valid` in `init_schema.sql` to version `11`.
  - `agent_history_preparation_valid` strictly checks:
    - `doc->'skills'` is a JSON object with exact 3 keys `{"mode", "items", "withheld"}` and `mode IN ('inline', 'on_demand')`.
    - `items` is an array (`<= 64`) of objects with exact 8 keys `{"skill_id", "revision_id", "revision_number", "slug", "name", "description", "instructions", "layer"}` (`layer IN ('agent','department','desk','step')`, valid UUIDs, `revision_number >= 1`, `octet_length(instructions) BETWEEN 1 AND 16384`).
    - `withheld` is an array (`<= 64`) of objects with exact 7 keys `{"skill_id", "revision_id", "revision_number", "slug", "name", "layer", "reason"}` (`layer IN ('department','desk','step')`, `reason = 'skill.unit_unavailable'`).
    - Threshold agreement: `sum(octet_length(item->>'instructions')) <= 8192` iff `mode = 'inline'`, and `> 8192` iff `mode = 'on_demand'`.
    - Tool agreement: `EXISTS(tool IN tools WHERE target->>'kind' = 'read_skill')` iff `mode = 'on_demand'`; `read_skill` tool has `name = 'read_skill'` and no `origin`, while every other tool requires `origin`.
    - `ModelOnly` (`selection->>'mode' = 'model_only'`): `mode = 'inline'`, `tools = []`, all `items[*]->>'layer' = 'step'`, and total `octet_length(instructions) <= 4096`.
  - `checkpoint.rs::record_on` for `ModelOnly` asserts `prepared["tools"] == json!([])` and `prepared["skills"]["mode"] == json!("inline")`.
  - `agent_history/frozen.rs::restore_on` and `agent_history/preparation.rs::restore_model_only_on` restore `skills` via `with_skills`.
- **Step record & docs (`FBL-P04-G1` non-blocking notes):**
  - Load `skills` in `run_views.rs` from `frozen_preparation->'skills'` (or `workflow_prepared->'skills'`) and render in `pages/workflow_runs/step.rs` inside `unrestricted_step_body` (matching `step.agent` so restricted runs never leak step-skill metadata).
  - Update `src/adapters/http/pages/workflow_runs/provenance.rs:57` copy ("model-only steps use no tools or agent skills; only inline step skills apply.").
  - Update `docs/workflow-language-v1.md` to document layer skills and `read_skill` as the one built-in a step receives without the agent's grant.

### 4. Views & Routes (Batch D)

- **Company skills page & routes** (`pages/company_skills.rs`, `routes/skill_library.rs`, `routes/skill_library/{json,bundles}.rs`):
  - Carry `expected_revision_id` on edit form, JSON PUT, and bundle replace.
  - Render revision history (author, source: `manual` / `reviewed fold` / `restore`, timestamp), diff between any two revisions reusing `pages::workflow_authoring::versions::diff_block`, linear restore action, and **access-scoped "Where used" (`FBL-P04-G1-F6`)**: filter named layer attachments and live agent revisions via `unit_management_role` / `workflow_definition_management_role` / `agent_management_role`, collapsing unmanaged references into an aggregate `hidden_count` without leaking unmanaged names or IDs.
- **Layer skills UI & JSON API** (department workspace learning tab, desk settings learning card, workflow authoring learning card):
  - Attach eligible skill (instructions-only, visibility-scoped), reorder up/down (`0..=7`), detach; show non-blocking warning on step attach when any active workflow binding would withhold the skill.
- **Browser script, existing tests & CSS**:
  - Update existing tests directly touching removed `skills` columns (`autonomous_agent_storage_skill_lifetime_tests.rs`, `agent_publication/tests/races.rs`, `agent_runtime_tests.rs`, `skill_bundle_copy_concurrency_tests.rs`) preserving their exact lifetime/race assertions.
  - Update `scripts/tests/skill-bundle-browser.mjs` (syntax-checked with `node --check`).
  - Use only classes already compiled in `assets/app.css` (0 missing classes verified by static audit; Tailwind/Playwright CLIs `NOT EXERCISED` per `FBL-N002`).

## Focused Verification Plan

On a fresh temporary PostgreSQL database `open_bots_learning_p04` (dropped afterwards):
1. `cargo fmt --check` & `git diff HEAD --check`
2. `sqlx migrate run` (fresh DB) & `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`
3. `cargo clippy --locked --offline --all-targets -- -D warnings`
4. `cargo test --locked --offline --test source_modules`
5. Focused DB tests (`skill_revision_`, `layer_skill_`, `autonomous_agent_storage_skill_`, `unit_resource_skills_`, `agent_publication`, `agent_history`, `learning_`, `blueprint_`, `skill_bundle_`, `exactness`) covering every item in `04` §"Focused checks" (including real concurrent edit conflict via `Barrier`).
6. Static CSS audit vs `assets/app.css` (0 missing classes) & `node --check scripts/tests/skill-bundle-browser.mjs`.
