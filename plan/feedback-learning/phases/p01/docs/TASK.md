# Phase p01 — Learning records and prompt layers

## Metadata

- **Phase ID:** `p01`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p01/docs`
- **Original requirements:**
  - `/Users/mac02/dev/openbot/plan/feedback-learning/README.md`
  - `/Users/mac02/dev/openbot/plan/feedback-learning/01-learning-records-and-prompt-layers.md`
- **Applicable instructions:**
  - `/Users/mac02/dev/openbot/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/application/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/adapters/persistence/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/adapters/http/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/adapters/http/pages/AGENTS.md`
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/feedback-learning/COORDINATION.md` (last checked rev `1`, applicable plan-wide instructions: `FBL-I001 / r1`, `FBL-I002 / r1`, `FBL-I003 / r1`; cross-phase notices: none; pinned copies: `logs/FBL-P01-B1-G1-coord-r1.md`, `logs/FBL-P01-B1-R1-coord-r1.md`, `logs/FBL-P01-B1-R2-coord-r1.md`)
- **Worktree / branch:** `/Users/mac02/dev/openbot` on `main` (user authorized working directly in primary workspace sequentially across `p01`–`p06`)
- **Starting commit:** `2a208483183cabf58229d4edfda9fd271556113f` (working tree clean; preserved pre-existing changes: none)
- **Current base / HEAD / digest / exclusions:** Base `2a208483183cabf58229d4edfda9fd271556113f`, HEAD `2a208483183cabf58229d4edfda9fd271556113f`, frozen digest `40c8a19173b3975df3651e7f4f4af5f7032d6deefda81d76a100db93dc1a94a0`; snapshot exclusions: `plan/feedback-learning/COORDINATION.md`, `plan/feedback-learning/phases/p01/docs`
- **Prerequisites:** None (first phase)
- **Conversation IDs & settings:**
  - Root / Author (A): `ddae2b0c-4a52-4aee-b854-8f0a7c58a613`, Gemini 4 Neon (High) (confirmed by session setting)
  - Reviewer (B): `39841c5f-81e6-487a-a630-c79276c7a4ef`, fallback `gemini-4-neon-high` via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`). Quota check (`agy usage --json` @ 2026-12-14): `Claude and GPT models` `3p-weekly = 0` (0% remaining, resets `2026-12-20T09:31:20Z`), `3p-5h = disabled` -> pre-authorized fallback to Gemini 4 Neon (High).
  - Context handling: Antigravity host-default auto-compaction (no percentage override available; disclosed to user).
- **Owned paths / contracts:** `migrations/20260817000000_init_schema.sql`, `.sqlx/`, `src/domain/entities/learning.rs`, `src/application/learning/`, `src/adapters/persistence/learning/`, `src/adapters/persistence/channel.rs` (`write_channel_settings_on`), `src/adapters/persistence/department/lifecycle.rs` (`update_department_on`), `src/application/workflow/agent.rs` (`PREPARED_AGENT_VERSION`, `with_practices`, `preamble`), `src/application/workflow/agent_practices.rs`, `src/adapters/persistence/workflow/agent_history/{preparation,frozen,checkpoint,scope}.rs`, `src/adapters/persistence/workflow/agent_history_views/projection.rs`, `src/adapters/persistence/workflow/run_views.rs`, `src/application/workflow/run_views.rs`, `src/adapters/http/pages/workflow_runs/step.rs`, `src/adapters/http/pages/{department_workspace,channel_settings,workflow_authoring}`, `src/adapters/http/routes/{learning,department_workspace,ui_channels,workflows}`, `assets/app.css`.
- **Resources:** Dedicated phase test database `open_bots_learning_p01` (created/migrated/dropped for phase verification; dev DB `open_bots` reset via `./scripts/reset-db.sh --all` before `cargo sqlx prepare -- --all-targets`).
- **Status:** `accepted` (`FBL-P01-B1-R2` **PASS**, verified digest `40c8a19173b3975df3651e7f4f4af5f7032d6deefda81d76a100db93dc1a94a0`)
- **Next action:** None for `p01` (accepted; Reviewer B `39841c5f-81e6-487a-a630-c79276c7a4ef` terminated; advancing to `p02`).

## Batch plan

Single cohesive phase batch `FBL-P01-B1` covering all of Phase 01 (Storage/modes/caps, Authority/commands, Rendering/freezing/run-inspection across every model step, and Management views + JSON API + CSS).

---

## Architecture Gate: `FBL-P01-B1-G1 / rev 2`

Changes from `rev 1`: resolves `FBL-P01-B1-G1-F1` through `F6` and incorporates `S1`–`S2`.

### D1. Schema, modes, immutability, and tenant integrity (`migrations/20260817000000_init_schema.sql`)

1. **Department & desk learning modes:**
   - `departments`:
     - `learning_mode text NOT NULL DEFAULT 'off'` with `CHECK (learning_mode IN ('off', 'review', 'auto'))`
     - `learning_revision bigint NOT NULL DEFAULT 0 CHECK (learning_revision >= 0)`
     - `learning_mode_changed_by uuid`, `learning_mode_changed_at timestamptz`, `learning_mode_change_reason text`
     - `CHECK ((learning_revision = 0 AND learning_mode_changed_by IS NULL AND learning_mode_changed_at IS NULL AND learning_mode_change_reason IS NULL) OR (learning_revision > 0 AND learning_mode_changed_by IS NOT NULL AND learning_mode_changed_at IS NOT NULL AND learning_mode_change_reason IS NOT NULL AND char_length(btrim(learning_mode_change_reason)) BETWEEN 1 AND 500))`
   - `channels`:
     - `learning_mode text NULL` with `CHECK (learning_mode IS NULL OR learning_mode IN ('off', 'review', 'auto'))`
     - `learning_revision bigint NOT NULL DEFAULT 0 CHECK (learning_revision >= 0)`
     - `learning_mode_changed_by uuid`, `learning_mode_changed_at timestamptz`, `learning_mode_change_reason text`
     - Room guard: `CHECK (kind = 'desk' OR (learning_mode IS NULL AND learning_revision = 0))`
     - Public-desk guard: `CHECK (learning_mode IS DISTINCT FROM 'auto' OR access_mode <> 'public')`
     - Audit shape CHECK matching `departments`.
   - Channel access-mode interaction: `src/adapters/persistence/channel.rs:write_channel_settings_on` (called by `src/adapters/persistence/channel_edit.rs:update_channel_on`, which is reached by both `channel.rs:update` and `src/adapters/persistence/blueprint_apply/channels.rs:update_on`) checks/maps the public-desk `auto` CHECK violation to `AppError::BadRequest("Public desks cannot use automatic learning mode; change the desk's learning mode first.")`, preserving audit history rather than silently overwriting the mode.
   - SQL function `public.learning_mode_effective(p_company_id uuid, p_channel_id uuid) RETURNS text LANGUAGE sql STABLE`:
     - Joins `channels` and `departments` on `(company_id, department_id)`.
     - Returns `NULL` if channel does not exist in `p_company_id`.
     - Returns `'off'` if `channel.kind <> 'desk'`.
     - Computes `raw := COALESCE(channel.learning_mode, department.learning_mode)`.
     - If `channel.access_mode = 'public'` AND `raw = 'auto'`, returns `'review'`; otherwise returns `raw`.
     - Rust calls `SELECT public.learning_mode_effective($1, $2)` as the single source of truth.

2. **`public.learnings` table:**
   - Columns:
     - `id uuid NOT NULL PRIMARY KEY`
     - `company_id uuid NOT NULL`
     - `scope text NOT NULL CHECK (scope IN ('department', 'desk', 'step'))`
     - `department_id uuid`
     - `channel_id uuid`
     - `workflow_id uuid`
     - `step_key text`
     - `kind text NOT NULL CHECK (kind IN ('rule', 'example'))`
     - `text text NOT NULL CHECK (btrim(text) = text AND octet_length(text) BETWEEN 1 AND 512)`
     - `label text`
     - `access_level public.access_level NOT NULL DEFAULT 0`
     - `origin text NOT NULL CHECK (origin IN ('manual', 'reviewed', 'automatic'))`
     - `decision_id uuid`
     - `pass_run_id uuid`
     - `created_by jsonb NOT NULL CHECK (public.valid_creation_provenance(created_by))`
     - `created_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP`
     - `state text NOT NULL DEFAULT 'active' CHECK (state IN ('active', 'retired'))`
     - `retired_at timestamptz`
     - `retired_by jsonb`
     - `retired_reason text`
     - `replaces_id uuid`
   - Constraints & composite tenant-scoped FKs (**F4 fix**: `ON DELETE CASCADE` ONLY on company and the three scope owners — department, desk, workflow definition; NO cascade on `decision_id` or `pass_run_id`):
     - `UNIQUE (company_id, id)`
     - `FOREIGN KEY (company_id) REFERENCES public.companies(id) ON DELETE CASCADE`
     - `FOREIGN KEY (company_id, department_id) REFERENCES public.departments(company_id, id) ON DELETE CASCADE`
     - `FOREIGN KEY (company_id, channel_id) REFERENCES public.channels(company_id, id) ON DELETE CASCADE`
     - `FOREIGN KEY (company_id, workflow_id) REFERENCES public.workflow_definitions(company_id, id) ON DELETE CASCADE`
     - `FOREIGN KEY (company_id, decision_id) REFERENCES public.workflow_decisions(company_id, id)` (`NO ACTION`)
     - `FOREIGN KEY (company_id, pass_run_id) REFERENCES public.workflow_runs(company_id, id)` (`NO ACTION`)
     - `FOREIGN KEY (company_id, replaces_id) REFERENCES public.learnings(company_id, id)` (`NO ACTION`, checked at end-of-statement so owner cascades remove superseded chains cleanly)
     - Scope shape CHECK:
       - `department`: `department_id IS NOT NULL AND channel_id IS NULL AND workflow_id IS NULL AND step_key IS NULL`
       - `desk`: `channel_id IS NOT NULL AND department_id IS NULL AND workflow_id IS NULL AND step_key IS NULL`
       - `step`: `workflow_id IS NOT NULL AND step_key IS NOT NULL AND btrim(step_key) = step_key AND octet_length(step_key) BETWEEN 1 AND 128 AND department_id IS NULL AND channel_id IS NULL`
     - Kind/label CHECK:
       - `(kind = 'rule' AND label IS NULL) OR (kind = 'example' AND scope = 'step' AND label IS NOT NULL AND btrim(label) = label AND octet_length(label) BETWEEN 1 AND 140)`
     - Origin CHECK:
       - `(origin = 'manual' AND decision_id IS NULL AND pass_run_id IS NULL) OR (origin = 'reviewed' AND decision_id IS NOT NULL AND pass_run_id IS NULL) OR (origin = 'automatic' AND pass_run_id IS NOT NULL AND decision_id IS NULL)`
     - State CHECK:
       - `(state = 'active' AND retired_at IS NULL AND retired_by IS NULL AND retired_reason IS NULL) OR (state = 'retired' AND retired_at IS NOT NULL AND retired_by IS NOT NULL AND public.valid_creation_provenance(retired_by) AND retired_reason IN ('manual', 'superseded', 'folded', 'orphan_retired'))`
     - `CHECK (replaces_id IS NULL OR replaces_id <> id)`
   - Indexes:
     - `CREATE UNIQUE INDEX learnings_one_active_replacement ON public.learnings (company_id, replaces_id) WHERE state = 'active' AND replaces_id IS NOT NULL;`
     - `CREATE INDEX learnings_active_department_idx ON public.learnings (company_id, department_id, created_at, id) WHERE state = 'active' AND scope = 'department';`
     - `CREATE INDEX learnings_active_desk_idx ON public.learnings (company_id, channel_id, created_at, id) WHERE state = 'active' AND scope = 'desk';`
     - `CREATE INDEX learnings_active_step_idx ON public.learnings (company_id, workflow_id, step_key, kind, created_at, id) WHERE state = 'active' AND scope = 'step';`
   - Triggers:
     - `guard_learning_desk_kind` (`BEFORE INSERT ON public.learnings`): when `NEW.scope = 'desk'`, verifies `(company_id, channel_id)` has `kind = 'desk'` (refuses rooms even under raw SQL).
     - `guard_learning_immutability` (`BEFORE UPDATE ON public.learnings`): refuses modifying any column except `state`, `retired_at`, `retired_by`, `retired_reason`; refuses updating an already `'retired'` row.
     - `guard_learning_replacement_scope` (`BEFORE INSERT ON public.learnings`): when `NEW.replaces_id IS NOT NULL`, verifies the replaced row has the same `(scope, department_id, channel_id, workflow_id, step_key, kind)`.

### D2. Caps, chain cap, concurrency protocol, and worst-case prompt bound

- Constants in `src/application/learning/limits.rs`:
  - `MAX_DEPARTMENT_RULES: usize = 12`
  - `MAX_DESK_RULES: usize = 20`
  - `MAX_STEP_RULES: usize = 10`
  - `MAX_STEP_EXAMPLES: usize = 20`
  - `MAX_DEPARTMENT_CHAIN_RULES: usize = 24`
  - `MAX_LEARNING_TEXT_BYTES: usize = 512`
  - `MAX_EXAMPLE_LABEL_BYTES: usize = 140`
  - `MAX_STEP_KEY_BYTES: usize = 128`
  - `MAX_MODE_REASON_CHARS: usize = 500`
  - Prompt-budget guard constants (calibrated so raising ANY cap above trips the worst-case test immediately — **F6 fix**):
    - `MIN_AGENT_RUN_HISTORY_FLOOR_TOKENS: u64 = 48_000`
    - `MAX_AGENT_RUN_PRACTICES_BYTES: usize = 28_500` (exact ceiling for 24+20+10 worst-case 512B rules + headings/prefixes; adding 1 more 512B rule or raising `MAX_LEARNING_TEXT_BYTES` exceeds this ceiling immediately)
    - `MAX_CLASSIFIER_PRACTICES_BYTES: usize = 19_200` (exact ceiling for 10 worst-case 512B rules + 20 worst-case 512B examples with 140B labels + headings/prefixes; raising `MAX_STEP_RULES`, `MAX_STEP_EXAMPLES`, `MAX_LEARNING_TEXT_BYTES`, or `MAX_EXAMPLE_LABEL_BYTES` exceeds this ceiling immediately)
- Error codes (`LearningError`, mapped cleanly to HTTP 409 / 400 with stable machine code):
  - `learning.cap_reached`
  - `learning.chain_cap_reached` (includes deepest affected department ID, name, and slug)
- **Unconditional lock order for ALL learning mutations (F3 fix):**
  1. **Global authority prefix first:** `workflow::management::begin(persistence, company, actor)` (`users FOR SHARE` -> `companies FOR NO KEY UPDATE`), followed by `authorize_person_with_locks` (`LevelActor` clearance) + `management_role_on` for the resolved target (`ManagementTarget::Unit(dept_id)` for department or desk's department, `ManagementTarget::Definition(workflow_id)` for step). Unauthorized or cross-tenant actors receive `AppError::NotFound`.
  2. **Scope owner row lock(s) `FOR UPDATE` + active-owner check (F2 fix):**
     - **Department scope:** lock target department + all its ancestors (up to root, bounded by `MAX_DEPARTMENT_DEPTH = 8`) + all its descendants (bounded by depth 8) in deterministic `ORDER BY id FOR UPDATE`. Verify target `department.archived_at IS NULL` (else `AppError::BadRequest("Archived departments cannot be changed.")`, enforced even for owners/admins).
     - **Desk scope:** lock `channels WHERE company_id = $1 AND id = $2 FOR UPDATE` (verify `kind = 'desk'`, else `AppError::NotFound`) and lock its owning `departments WHERE company_id = $1 AND id = channel.department_id FOR SHARE` (verify `department.archived_at IS NULL`, else `AppError::BadRequest("Archived departments cannot be changed.")`, enforced even for owners/admins).
     - **Step scope:** lock `workflow_definitions WHERE company_id = $1 AND id = $2 FOR UPDATE` (verify `NOT archived`, else `AppError::BadRequest("Archived workflows cannot be changed.")`).
  3. **Invariant checks & write:**
     - **Department add:** check `active_count(target_dept) < MAX_DEPARTMENT_RULES` (else `learning.cap_reached`), then recursive CTE from root down through target's ancestors and descendants (depth <= 8) computing cumulative active rule count on every path containing `target_dept`: if `max_path_count + 1 > MAX_DEPARTMENT_CHAIN_RULES`, refuse with `learning.chain_cap_reached` naming the deepest affected department (tie-broken by `depth DESC, slug ASC, id ASC`).
     - **Department reparenting (`src/adapters/persistence/department/lifecycle.rs:update_department_on`, called from `department.rs:update_unit_on`):** when `parent_id` changes, run the same chain-cap CTE on the moved subtree under its new parent before committing; refuse with `learning.chain_cap_reached` if any resulting path exceeds 24.
     - **Desk add:** count active desk rules `< MAX_DESK_RULES`, else `learning.cap_reached`.
     - **Step add:** count active step rules `< MAX_STEP_RULES` or active step examples `< MAX_STEP_EXAMPLES` for `(workflow_id, step_key, kind)`, else `learning.cap_reached`.
     - **Edit (supersede) & Retire:** lock scope owner row `FOR UPDATE`, check authority + active owner + clearance (`actor_level >= existing.access_level`, and for supersede also `actor_level >= new_level`, returning `AppError::Forbidden` if insufficient), then `UPDATE learnings SET state = 'retired', retired_at = clock_timestamp(), retired_by = $by, retired_reason = $reason WHERE company_id = $1 AND id = $2 AND state = 'active' RETURNING ...`. 0 rows affected: 404 if missing/wrong scope, 409 Conflict if already retired. Supersede inserts replacement with `replaces_id = old.id` in the same transaction; `learnings_one_active_replacement` is the DB backstop.
     - **Mode change (department or desk):** under steps 1–2, verify `learning_revision == expected_revision` (else 409 Conflict), validate trimmed reason 1–500 chars (else 400), for desk refuse `auto` when `access_mode == 'public'` (400), increment `learning_revision = learning_revision + 1` and record `changed_by`, `changed_at`, `reason`.
- **Worst-case prompt budget test (AC11 — F6 fix):**
  - Unit test builds worst-case `PreparedAgent` for `AgentRun` (24 dept + 20 desk + 10 step rules of 512B) and for `Classify`/`Decide` (10 rules of 512B + 20 examples of 512B + 140B labels), and asserts:
    1. Rendered practices bytes `<= MAX_AGENT_RUN_PRACTICES_BYTES` (and adding 1 more 512B rule exceeds `MAX_AGENT_RUN_PRACTICES_BYTES`);
    2. Rendered classifier practices bytes `<= MAX_CLASSIFIER_PRACTICES_BYTES` (and adding 1 more 512B rule or 1 more 512B+140B example exceeds `MAX_CLASSIFIER_PRACTICES_BYTES`);
    3. `PreparedAgent::history_budget(&LogicalSeed::default())` succeeds with `budget.request_limit - budget.mandatory_tokens - budget.reserved_output_tokens >= MIN_AGENT_RUN_HISTORY_FLOOR_TOKENS` (`48_000` tokens within `RigExecutionPolicy::default().request_input_tokens = 131_072`).
  - Raising any cap constant (`MAX_DEPARTMENT_CHAIN_RULES`, `MAX_DESK_RULES`, `MAX_STEP_RULES`, `MAX_STEP_EXAMPLES`, `MAX_LEARNING_TEXT_BYTES`, `MAX_EXAMPLE_LABEL_BYTES`) breaks this test immediately (`AGENTS.md` raised-limit rule).

### D3. Authority and access-level model (F2 fix)

- **Management authority (reads & writes):**
  - Department scope: `ManagementTarget::Unit(department_id)` (`manages_unit` — owner, admin, lead or deciding sponsor of unit or any ancestor up to depth 8).
  - Desk scope: `ManagementTarget::Unit(channel.department_id)` (for `kind = 'desk'`; rooms return `AppError::NotFound`).
  - Step scope: `ManagementTarget::Definition(workflow_id)` (manager of any department with a current active binding, else managing department).
  - Unauthorized actors or cross-tenant IDs return `AppError::NotFound` (404).
- **Archived-owner refusal:**
  - All mutations (`add`, `supersede`, `retire`, `set_mode`) on an archived department, a desk owned by an archived department, or an archived workflow definition are refused with `AppError::BadRequest` even for owners/admins. Reads (listing active/retired history) remain allowed for managers.
- **Access-level clearance rules (matching `may_write_document` in `src/domain/entities/knowledge.rs`):**
  - `add`: requires `actor_level >= access_level`, else `AppError::Forbidden`.
  - `edit/supersede`: requires `actor_level >= existing.access_level` AND `actor_level >= new_access_level`, else `AppError::Forbidden`.
  - `retire`: requires `actor_level >= existing.access_level`, else `AppError::Forbidden`.
  - `list`: authorized managers see all learnings in scope; any learning with `access_level > viewer_level` returns a restricted placeholder (`text: None`, `label: None`, `restricted: true`, retaining `id`, `scope`, `kind`, `origin`, `access_level`, `state`, `created_at` — never leaking `text` or `label`).

### D4. Prompt rendering, `PREPARED_AGENT_VERSION` 9 -> 10, freezing, and run inspection (F1, F5, S1, S2 fixes)

1. **`PreparedPractices` (`src/application/workflow/agent_practices.rs`):**
   - Always serialized on `PreparedAgent` as `practices: PreparedPractices` (`{ "groups": [...] }`).
   - `PracticeGroup { scope: PracticeScope, entries: Vec<PreparedPractice> }`:
     - `PracticeScope`: `Company`, `Department { id: Uuid, name: String, slug: String }`, `Desk { channel_id: Uuid }`, `Step { workflow_id: Uuid, step_key: String }`.
     - `PreparedPractice`: `id: Uuid`, `kind: LearningKind` (`rule` | `example`), `text: String`, `#[serde(skip_serializing_if = "Option::is_none")] label: Option<String>`, `access_level: AccessLevel`, `origin: LearningOrigin` (`manual` | `reviewed` | `automatic`).
   - `PreparedAgent::with_practices(mut self, practices: PreparedPractices) -> AppResult<Self>`:
     - Rejects if `self.history.is_some()`.
     - Accepts all three `ModelStep` variants (`AgentRun`, `Classify`, `Decide`).
     - Refuses any non-`Step` group when `self.step != ModelStep::AgentRun`.
     - Refuses any `Example` entry when `self.step == ModelStep::AgentRun`.
     - Validates every entry's shape (`Example` iff `label.is_some()` and `Step` scope).
     - Rebuilds `self.preamble`.
   - **Builder-order safety (S1):** `with_department`, `with_practices`, and `with_scope_context` in `src/application/workflow/agent.rs` ALL pass `(&self.selection, self.department.as_ref(), &self.practices, self.scope_context.as_ref())` to `preamble(...)` so calling them in any order never drops practices.
   - **Preamble rendering (`agent.rs:preamble`):**
     - Order: agent instructions -> `department` -> `practices` -> `scopes` -> `skills` -> closing untrusted-data sentence(s) -> `MEMORY_USAGE`.
     - If `practices.is_empty()`: renders nothing (preserves exact existing preamble).
     - If non-empty:
       ```text
       \n\nPractices this company asks you to follow; later entries are more specific:
       Company:
       - <rule text>
       Department <Name> (<slug>):
       - <rule text>
       This desk:
       - <rule text>
       This step (<step_key>):
       - <rule text>
       - Corrected example: "<text>" → <label>
       ```
       (Only non-empty layers print headings, ordered root -> ancestor departments -> desk's department -> desk -> step; within each layer ordered by `created_at ASC, id ASC`.)
2. **Loading, level enforcement, freezing, and ambiguous-commit recovery (F1 fix):**
   - Add `workflow_id: Uuid` to `scope::Facts` (selected from `workflow_runs.workflow_id`).
   - In `candidate_on` (strictly read-only — zero writes to `workflow_runs`, safe for `plan_on`, `capture_targets_on`, `scopes_on`, `proof_on`):
     - Compute `read_ceiling = super::super::memory_steps::read_ceiling_for(tx, claim.fence).await?`.
     - Load active practices at `access_level <= read_ceiling`:
       - `ModelStep::AgentRun`: if `facts.channel_id` is `Some(channel)` with `kind = 'desk'` (NOT `'room'`), load department chain from root down to `channel.department_id` (depth <= 8) + desk rules; always load step rules (`kind = 'rule'`) for `(facts.workflow_id, facts.step.as_str())`.
       - `ModelStep::Classify | ModelStep::Decide`: load ONLY step rules and examples for `(facts.workflow_id, facts.step.as_str())`.
     - Attach via `prepared = prepared.with_practices(practices)?`.
   - **Freezing & restoring `agent.run` (`candidate.context.is_some()`):**
     - `frozen::restore_on`: deserialize `saved["practices"]` and call `.with_practices(saved_practices)?` BEFORE `.with_frozen_history(history)?`. Never reload live learnings on resume. Full `serde_json::to_value(&prepared) == saved` equality check remains enforced.
     - `frozen::freeze_on`: after `restore_on` returns `None`, BEFORE `selection::select_on`: if `let Some(level) = prepared.practices().max_access_level()` and `level > AccessLevel::PUBLIC`, call `raise_content_level_on(db, scope.company, scope.run, level).await?` in the same transaction so `selection::select_on`, `history.content_level`, `agent_history_exchanges.access_level`, and `audience_on` all observe it atomically.
   - **Freezing, restoring & ambiguous-commit proof for `ModelOnly` (`ai.classify` / `decision.agent`, `candidate.context.is_none()` — F1 fix):**
     - Shared helper `restore_model_only_on(tx, claim.fence, candidate.prepared)` reads `SELECT workflow_prepared FROM task_harness_runs WHERE company_id=$1 AND workflow_run_id=$2 AND workflow_execution_id=$3 AND task_id=$4`.
     - If a saved row exists:
       1. Verify `saved["version"] == PREPARED_AGENT_VERSION` (else `invalid()`).
       2. Deserialize `saved["practices"]` and apply `candidate.prepared.with_practices(saved_practices)?`.
       3. Verify `serde_json::to_value(&restored) == saved` (else `AppError::Conflict("Frozen model preparation changed")`).
       4. Return `Some(restored)` (never reloading live learnings on retry/resume).
     - In `prepare_on` (`candidate.context.is_none()`):
       - If `restore_model_only_on` returns `Some(restored)`: return `End::Rollback(Preparation::Ready(Box::new(restored)))` (after `live_window` check).
       - If `None` (first attempt): if `let Some(level) = candidate.prepared.practices().max_access_level()` and `level > AccessLevel::PUBLIC`, call `raise_content_level_on(tx, company, run, level).await?` in the same transaction, then `End::Commit(Preparation::Ready(Box::new(candidate.prepared)))`.
     - In `proof_on` (`candidate.context.is_none()`, called after `Attempt::Ambiguous`):
       - If `restore_model_only_on` returns `Some(restored)`: verify `workflow_runs.content_level >= restored.practices().max_access_level().unwrap_or(AccessLevel::PUBLIC)` (else `Evidence::NotApplied`), then return `Evidence::Applied(Preparation::Ready(Box::new(restored)))`.
       - If `None`: if `let Some(level) = candidate.prepared.practices().max_access_level()` and `level > AccessLevel::PUBLIC`, query `workflow_runs.content_level` and return `Evidence::Applied` ONLY if `content_level >= level`; otherwise return `Evidence::NotApplied` so Transaction 1's rollback never leaks elevated practices on a level-0 run.
3. **Version bump 9 -> 10 across ALL strict readers (F1, S2 fixes):**
   - `src/application/workflow/agent.rs`: `pub const PREPARED_AGENT_VERSION: u8 = 10;`
   - `src/adapters/persistence/workflow/agent_history/checkpoint.rs:record_on`: move `if prepared["version"] != crate::application::workflow::agent::PREPARED_AGENT_VERSION { return Err(invalid()); }` ABOVE the `if actual_mode == AgentUseMode::ModelOnly` early return so `attach_on`, `linked_on`, `require_active_on`, and `accepted_on` enforce version 10 for ALL three model step kinds.
   - `src/adapters/persistence/workflow/agent_history_views/projection.rs:82` (uses `PREPARED_AGENT_VERSION`).
   - `migrations/20260817000000_init_schema.sql`:
     - `agent_history_checkpoint_matches`: `checkpoint.workflow_prepared->>'version'='10'`
     - `agent_history_preparation_valid`: `document->>'version' IS DISTINCT FROM '10'`, plus strict JSONB validation of `document->'practices'`:
       - `jsonb_typeof(document->'practices') = 'object'` and `(document->'practices' - ARRAY['groups']::text[]) = '{}'::jsonb` and `jsonb_typeof(document->'practices'->'groups') = 'array'`
       - For every group element: object with keys subset of `['scope','entries']` (both present), `jsonb_typeof(scope) = 'object'`, `jsonb_typeof(entries) = 'array'`
       - For every entry element: object with keys subset of `['id','kind','text','label','access_level','origin']`, `jsonb_typeof(access_level) = 'number'`, `(entry->>'access_level')::smallint BETWEEN 0 AND source.knowledge_ceiling`, tracking `highest_practice := GREATEST(highest_practice, (entry->>'access_level')::smallint)` initialized to `0` (`COALESCE` safe for empty groups)
       - `source.content_level >= highest_practice`
4. **Run step inspection (F5 fix):**
   - `StepView` (`src/application/workflow/run_views.rs`) gains `pub practices: Vec<StepPracticeView>` (`id`, `scope_label`, `origin`, `kind`, `access_level`, `text: Option<String>`, `label: Option<String>`, `restricted: bool`).
   - `step_view` (`src/adapters/persistence/workflow/run_views.rs`) loads `practices` from `task_harness_runs.workflow_prepared->'practices'` (falling back to `agent_history_exchanges.frozen_preparation->'practices'` before checkpoint open).
   - In `StepView::project(visibility)` (`src/application/workflow/run_views.rs:303`):
     - **Before** `if visibility.is_visible()`, always apply per-practice level filtering: for every `practice` in `&mut self.practices`, if `practice.access_level > visibility.viewer`, set `practice.text = None; practice.label = None; practice.restricted = true;`.
     - When `!visibility.is_visible()` (`payload_restricted = true`), keep `self.practices` (metadata + per-practice redaction already applied; practices at `<= visibility.viewer` retain text, practices `> visibility.viewer` carry only `id`, `scope_label`, `origin`, `kind`, `access_level`, `restricted: true`).
   - In `run_step_body` (`src/adapters/http/pages/workflow_runs/step.rs`): render the "Practices frozen for this step" section in BOTH the `payload_restricted` branch (alongside `{calls}`) and the unrestricted branch, showing scope, origin, ID, level, and either escaped text/label (when `!restricted`) or `Restricted practice (level N)` placeholder (when `restricted`).

### D5. Management views & JSON API (Batch D)

1. **Department workspace (`src/adapters/http/pages/department_workspace/` + `src/adapters/http/routes/department_workspace.rs`):**
   - Add `DepartmentTab::Learning` on the department detail page (`/ui/departments/{department}?tab=learning`), shown in tab nav only for managers of that department; non-managers requesting `tab=learning` get 404.
   - Displays:
     - Current learning mode (`off`, `review`, `auto`) with revision-checked form, reason input (1–500 chars), and outsider-rule copy ("Auto mode never applies changes influenced by runs answering outsiders; public desks always review. Active learnings still apply regardless of mode; retire a learning to stop it.").
     - Department's active rules (origin, access level, edit/supersede & retire forms; restricted placeholder above viewer clearance) + add form.
     - Desk-by-desk summary (each desk in this department: name, access mode, override, effective mode, active rule count, link to desk settings).
     - Retired history.
2. **Desk settings (`src/adapters/http/pages/channel_settings.rs` + `src/adapters/http/routes/ui_channels.rs`):**
   - For desks (`kind == Desk`), add a Learning card (following `chat_mirror_card`):
     - Mode override (`inherit`, `off`, `review`, and `auto` ONLY when `access_mode != Public`, plus effective mode display and outsider-rule note), revision check, and reason input.
     - Desk's active rules (add, edit/supersede, retire) and retired history.
   - Rooms render NO learning card and refuse learning endpoints with 404.
3. **Workflow page (`src/adapters/http/routes/workflows/ui/authoring/` + `src/adapters/http/pages/workflow_authoring/`):**
   - Add a Step Learnings section on the workflow page grouped by `step_key` (active rules and examples, add/edit/retire forms, retired history).
   - **Orphan definition (S2):** Compare each learning's `step_key` against the model steps (`agent.run`, `ai.classify`, `decision.agent`) of the workflow's active version (latest published `workflow_versions` source if published, else current `workflow_definitions.source` draft); any `step_key` absent from that version is grouped under "Orphaned step learnings".
4. **JSON API (`src/adapters/http/routes/learning.rs`, mounted in `src/adapters/http/routes/mod.rs`):**
   - `GET/POST /api/companies/{company_id}/departments/{department_id}/learnings`
   - `PUT /api/companies/{company_id}/departments/{department_id}/learning-mode`
   - `GET/POST /api/companies/{company_id}/channels/{channel_id}/learnings`
   - `PUT /api/companies/{company_id}/channels/{channel_id}/learning-mode`
   - `GET/POST /api/companies/{company_id}/workflows/{workflow_id}/learnings`
   - `POST /api/companies/{company_id}/learnings/{learning_id}/supersede`
   - `POST /api/companies/{company_id}/learnings/{learning_id}/retire`
   - All request payloads use `#[serde(deny_unknown_fields)]`. All HTML forms use CSRF/Origin protection, accessible `<label for=...>`, daisyUI 5 classes (no `input-bordered`), HTML escaping, and `./scripts/check-css.sh`.

---

## Inventories behind universal claims (`references/author-decisions.md`)

| Claim | Search (command, scope) | Hits | Disposition per hit |
| --- | --- | --- | --- |
| Every strict reader of `PREPARED_AGENT_VERSION` is updated 9 -> 10 | `trail grep "PREPARED_AGENT_VERSION"` + `grep -n "agent_history_checkpoint_matches\|frozen_preparation\|workflow_prepared\|->>'version'" migrations/20260817000000_init_schema.sql` | 5 sites: `src/application/workflow/agent.rs:29`, `agent_history/checkpoint.rs:47,128` (plus `record_on` line 40 `ModelOnly` bypass), `agent_history_views/projection.rs:82`, `init_schema.sql:15290` (`agent_history_checkpoint_matches`), `init_schema.sql:15362` (`agent_history_preparation_valid`) | Update constant in `agent.rs`, move version check above `ModelOnly` branch in `checkpoint.rs:record_on`, update both SQL functions `'9'` -> `'10'` with practices validation |
| Every caller of `candidate_on` tolerates practice loading without side effects | `trail callers "candidate_on" --depth 2` | 5 callers: `prepare_on`, `proof_on`, `recall::plan_on`, `recall::capture_targets_on`, `recall::scopes_on` | Keep `candidate_on` strictly read-only; raise `content_level` only on new freeze in `freeze_on` (`agent.run`) and new non-resumed prep in `prepare_on` (`Classify`/`Decide`), verified by `proof_on` on ambiguous commit |
| Every restore path of `PreparedAgent` restores frozen practices with version + equality check | `trail grep "restore_on"` + `checkpoints.rs:matching` + `preparation.rs:prepare_on,proof_on` | 2 paths: `agent_history/frozen.rs:restore_on` (`agent.run`) and `restore_model_only_on` in `preparation.rs` (`Classify`/`Decide` via `task_harness_runs.workflow_prepared`) | Both paths verify version 10, restore `practices` from saved JSON, and verify full JSON equality (`Conflict` on mismatch) |
| Every surface mutating `channels.access_mode` respects public-desk `auto` invariant | `trail grep "write_channel_settings_on"` + `trail callers "update_channel_on" --depth 2` | Single SQL write `src/adapters/persistence/channel.rs:write_channel_settings_on` called via `channel_edit.rs:update_channel_on` from both `channel.rs:update` and `blueprint_apply/channels.rs:update_on` + DB CHECK on `channels` | DB CHECK enforces everywhere; `write_channel_settings_on` returns clean `AppError::BadRequest` on `public` + `auto` conflict |
| Every surface reparenting `departments` respects the 24-rule chain cap | `trail grep "update_department_on"` | `src/adapters/persistence/department/lifecycle.rs:update_department_on` (called by `department.rs:update_unit_on`) | Check chain-cap CTE when `parent_id` changes; refuse with `learning.chain_cap_reached` if exceeded |
| Every `plan/feedback-learning/*.md` file is in `NO_BACKWARD_COMPATIBILITY_NOTES` | `grep -n "feedback-learning" src/main.rs` | Lines 218–224 (all 7 files present) | Already satisfied; `scripts/check-integration-docs.py` verifies |

## Risk prompts (`references/author-decisions.md`)

- **Production reach:** Mounted in production router (`src/adapters/http/routes/mod.rs`), `AppState` wires `LearningUseCases` over `PostgresPersistence`, `candidate_on`/`freeze_on`/`prepare_on` load and freeze practices for all three model steps in production execution, `step_view` projects practices on `/ui/workflow-runs/{run}/steps/{execution}`.
- **Trust:** Every management read/write runs under `workflow::management::begin` + `authorize_target_on`; unauthorized/cross-tenant callers get 404. Access-level clearance (`actor_level >= level`) enforced on `add`, `edit/supersede`, AND `retire` (403 Forbidden). Archived owners refuse writes even for owners/admins. Step preparation filters by `read_ceiling_for`, raises `workflow_runs.content_level` atomically, verifies durability in `proof_on`, and redacts text/label above viewer clearance in both management views and run step inspection (including under `payload_restricted`).
- **Provider contract:** N/A for external vendors; plain-text preamble rendered before untrusted-data boundary.
- **State:** `learnings.state` is `active` -> `retired` (terminal, immutable via trigger). Supersede retires old (`superseded`) and inserts replacement in one transaction guarded on `state = 'active'`.
- **Bounds:** `text` 1–512B, `label` 1–140B, `step_key` 1–128B, `reason` 1–500 chars, department 12, desk 20, step 10 rules + 20 examples, department chain 24 (CTE depth <= 8). Calibrated worst-case byte/token ceilings (`MAX_AGENT_RUN_PRACTICES_BYTES`, `MAX_CLASSIFIER_PRACTICES_BYTES`, `MIN_AGENT_RUN_HISTORY_FLOOR_TOKENS`) fail immediately if any cap is raised.
- **Concurrency:** Unconditional lock order: `users FOR SHARE` -> `companies FOR NO KEY UPDATE` -> scope owner row(s) `FOR UPDATE` (for department scope: ancestors + target + descendants in `ORDER BY id FOR UPDATE`) -> checks & write. Zero deadlocks with `update_department_on`, `update_channel_on`, `clear_role`; serializes competing adds and supersede vs retire.
- **Secrets:** None stored. Restricted learnings never leak `text` or `label` in HTML, JSON, or logs.
- **Copy:** Department workspace and desk settings state the outsider rule accurately and note that active learnings apply regardless of mode until retired.

## Contract impact (`references/verification-contracts.md`)

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `PREPARED_AGENT_VERSION` (9 -> 10) & `PreparedAgent.practices` | `agent.rs`, `agent_history/{preparation,frozen,checkpoint}.rs`, `agent_history_views/projection.rs`, `init_schema.sql` (`agent_history_preparation_valid`, `agent_history_checkpoint_matches`), `run_views.rs`, existing `agent_history*` tests | Update all 5 strict readers in lockstep (including `ModelOnly` in `checkpoint.rs:record_on`); freeze/restore + `proof_on` durability for all 3 model steps | `learning_`, `agent_department_`, `agent_history`, fresh-migration prepare+checkpoint+resume |
| `departments` & `channels` schema (`learning_mode`, `learning_revision`, audit cols) | `init_schema.sql`, `channel.rs:write_channel_settings_on` (via `channel_edit.rs:update_channel_on` & `blueprint_apply/channels.rs:update_on`), `department/lifecycle.rs:update_department_on`, `.sqlx/` cache | Defaults keep existing writers valid; `write_channel_settings_on` guards `public`+`auto`; `update_department_on` guards chain cap on reparent; regenerate `.sqlx/` | `learning_`, `cargo sqlx prepare --check -- --all-targets` |
| `StepView` (`practices` field) & `run_step_body` | `application/workflow/run_views.rs`, `adapters/persistence/workflow/run_views.rs`, `adapters/http/pages/workflow_runs/step.rs` | Per-practice redaction runs before `visibility.is_visible()`; `run_step_body` renders practices in both restricted and unrestricted branches | `learning_` run inspection test + existing `run_views` tests |
| `DepartmentTab` (`Learning` variant) | `application/department_workspace/request.rs`, `adapters/http/routes/department_workspace.rs`, `adapters/http/pages/department_workspace/detail.rs` | Keep inspector tabs restricted to `Work | Members | Desks`; gate `Learning` tab on detail page to department managers (404 for non-managers) | `learning_` UI route tests + existing `department_workspace` tests |

## Acceptance mapping (`references/verification-contracts.md`)

| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| AC1: Scope shapes, bounds, public-desk `auto` CHECK, room refusal (`01` A1–A2) | Direct Postgres + `LearningUseCases` + `write_channel_settings_on` on `departments`, `channels` (desk/public/room), `learnings` (dept/desk/step, rule/example, text/label bounds, immutability, no cascade on decision/pass_run) | Valid rows insert; invalid shapes, >512B text, >140B label, example on desk/dept, public desk `auto` (direct and via channel access_mode flip), room mode/learning, and non-retirement UPDATEs fail | `learning_storage_shapes_bounds_and_public_desk_check` (`logs/p01-tests-learning.txt`) | PASS |
| AC2: Effective-mode resolution (`01` A1) | `learning_mode_effective` via Rust use case across inherit/override, public desk under `auto` department, room | Public desk under `auto` department returns `review`; room returns `off`; non-public desk inherits `auto` or applies override | `learning_effective_mode_resolution` (`logs/p01-tests-learning.txt`) | PASS |
| AC3: Mode change revision check, archived refusal & audit (`01` B3) | `set_department_learning_mode`, `set_desk_learning_mode` with stale revision, blank/overlong reason, archived dept/desk (as owner), valid update | Stale revision -> 409; blank/>500-char reason -> 400; archived dept/desk -> 400 even for owner; valid update increments revision and persists actor/time/reason | `learning_mode_revision_and_audit` (`logs/p01-tests-learning.txt`) | PASS |
| AC4: Authority, clearance & level redaction (`01` B2, B4) | Dept/desk/step list/add/supersede/retire/mode via `LearningUseCases` & HTTP routes as owner/admin, parent head, child lead, bound-dept manager, lower-clearance manager, non-manager, cross-tenant user | Non-manager & cross-tenant -> 404; parent head manages child dept & desk; step follows active binding rule; lower-clearance manager gets 403 on add/supersede/retire above clearance and restricted placeholder on list; archived owner refuses mutations | `learning_authority_and_level_redaction` (`logs/p01-tests-learning.txt`) | PASS |
| AC5: Scope cap & chain cap including deep descendant & reparenting (`01` A4) | 13th dept rule, 21st desk rule, 11th step rule, 21st step example, 25th rule across ancestor+deep-descendant chain, and reparenting exceeding 24 | Refused with `learning.cap_reached` / `learning.chain_cap_reached` naming deepest affected department | `learning_caps_and_chain_cap_deep_descendant` (`logs/p01-tests-learning.txt`) | PASS |
| AC6: Competing adds for last slot (`01` A4) | Two concurrent tasks racing on 12th dept rule, 20th desk rule, and 24th chain-cap slot (Root + Child) | Exactly one succeeds, the other gets `learning.cap_reached` / `learning.chain_cap_reached`, final count never exceeds cap | `learning_competing_adds_for_last_slot` (`logs/p01-tests-learning.txt`) | PASS |
| AC7: Supersede racing retire (`01` A3) | Two concurrent tasks racing supersede vs retire on same active row | Exactly one wins, the other gets Conflict; old row retired once; at most one active replacement | `learning_supersede_racing_retire` (`logs/p01-tests-learning.txt`) | PASS |
| AC8: Render order & layer isolation (`01` C1–C3, Acceptance #1–#2) | Real `AgentPreparation` on `agent.run` (desk with root->dept->child->desk->step, other desk in same dept, room, desk-less run) and `ai.classify`/`decision.agent` | `agent.run` on desk gets root->dept->desk->step in exact order and nowhere else; other desk omits first desk's rule; room/desk-less gets step only; `Classify`/`Decide` get only own step rules & `Corrected example: "<text>" → <label>` | `learning_render_order_and_step_isolation` + `learning_model_only_step_isolation_and_examples` (`logs/p01-tests-learning.txt`) | PASS |
| AC9: Level filtering & raised content level (`01` C1, Acceptance #3) | Level-6 learning prepared on step with ceiling < 6 vs ceiling >= 6 (for both `agent.run` and `ai.classify`), plus `proof_on` ambiguity check | Ceiling < 6 excludes level-6 learning and leaves `content_level` unchanged; ceiling >= 6 includes it and raises `workflow_runs.content_level` to 6 in same transaction; `proof_on` refuses unraised `content_level` | `learning_level_filtering_and_content_level_rise` + `learning_model_only_level_filter_content_rise_and_frozen_restore` (`logs/p01-tests-learning.txt`) | PASS |
| AC10: Frozen restore after mid-run retirement + fresh migration checkpoint/resume (`01` C4, Acceptance #4) | Real prepare -> checkpoint -> retire learning -> resume for BOTH `agent.run` and `ai.classify`/`decision.agent` on freshly migrated DB | Resumed step restores exact frozen practices and matches checkpoint without reloading retired/new learnings; SQL validators and `record_on` accept version 10 and reject forged version 9 for both `Tools` and `ModelOnly` | `learning_frozen_restore_after_mid_run_retirement` + `learning_model_only_level_filter_content_rise_and_frozen_restore` (`logs/p01-tests-learning.txt`) | PASS |
| AC11: Worst-case prompt budget test (`01` A4) | `PreparedAgent::history_budget` + tight practices ceilings (`MAX_AGENT_RUN_PRACTICES_BYTES = 28_200`, `MAX_CLASSIFIER_PRACTICES_BYTES = 19_000`) with max-cap 512B rules (`agent.run`) and max-cap rules+examples (`Classify`/`Decide`) | Fits `request_input_tokens` (131,072) with `>= MIN_AGENT_RUN_HISTORY_FLOOR_TOKENS` and `<= MAX_*_PRACTICES_BYTES`; `+1` rule/example exceeds ceiling so raising any cap fails immediately | `learning_worst_case_prompt_budget_fits_context` (`logs/p01-tests-learning.txt`) | PASS |
| AC12: Cascades on deletion including superseded chain (`01` A2) | Delete desk, workflow definition, department, and whole company each holding active + retired + superseded (`L2.replaces_id = L1.id`) learnings | Cascading delete removes owned learnings cleanly with no FK failure | `learning_cascades_on_owner_deletion` (`logs/p01-tests-learning.txt`) | PASS |
| AC13: Run step inspection (`01` C5) | `step_view` & `run_step_body` for cleared viewer vs lower-level viewer (where `payload_restricted == true`) | Cleared viewer sees scope, origin, ID, level, and text; lower-level viewer sees practices section even under `payload_restricted` with scope, origin, ID, level, text for practices `<= viewer` and restricted placeholder for practices `> viewer` | `learning_run_step_inspection_and_level_redaction` (`logs/p01-tests-learning.txt`) | PASS |
| AC14: Management views, JSON API, CSRF/escaping, CSS (`01` D1–D5) | HTTP/UI rendering, escaping, `deny_unknown_fields`, orphan detection, non-manager 404, CSRF cross-origin refusal on all 11 `UI_WRITE_ROUTES`; CSS static class audit vs `assets/app.css` | All surfaces enforce authority, CSRF/escaping, `deny_unknown_fields`, revision checks, outsider-rule copy, 0 missing Tailwind classes (live `tailwindcss` CLI NOT EXERCISED — `node_modules` absent in checkout) | `learning_http_views_and_json_api` + `learning_every_ui_write_refuses_cross_origin_cookie_post` (`logs/p01-tests-learning.txt`); CSS CLI `NOT EXERCISED` in `logs/FBL-P01-B1-R1.evidence.json` | PASS (CSS CLI NOT EXERCISED) |
| AC15: Regression & repository gates (`01` Focused checks, `AGENTS.md`) | `department_context_`, `agent_history`, `workflow_classify_`, `department_workspace_`, `every_workspace_write_refuses_a_cross_origin_cookie_post`, `sqlx migrate run`, `cargo sqlx prepare --check -- --all-targets`, `cargo test --test source_modules`, `scripts/check-integration-docs.py`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` | All pass cleanly (226 affected tests passed, 0 failed, 3 ignored) | `logs/p01-tests-affected.txt`, `logs/p01-migrate.txt`, `logs/p01-sqlx-check.txt`, `logs/p01-source-modules.txt`, `logs/p01-integration-docs.txt`, `logs/p01-fmt.txt`, `logs/p01-clippy.txt` | PASS |

## Check results

- **R2 Evidence manifest (`FBL-P01-B1-R2`):** `logs/FBL-P01-B1-R2.evidence.json` (artifact digest `40c8a19173b3975df3651e7f4f4af5f7032d6deefda81d76a100db93dc1a94a0`, validated by `check-evidence.py` and `scripts/check-workflow-evidence.py`)
  - `cargo fmt --all -- --check && git diff HEAD --check` -> **PASS** (`logs/p01-r2-fmt.txt`)
  - `python3 scripts/check-integration-docs.py` -> **PASS** (`logs/p01-r2-integration-docs.txt`)
  - `SQLX_OFFLINE=true cargo clippy --locked --offline --all-targets -- -D warnings` -> **PASS** (`logs/p01-r2-clippy.txt`)
  - `SQLX_OFFLINE=true cargo test --locked --offline --test source_modules` -> **PASS** (`logs/p01-r2-source-modules.txt`)
  - `sqlx migrate run` + `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` -> **PASS** (`logs/p01-r2-migrate.txt`, `logs/p01-r2-sqlx-check.txt`)
  - `SQLX_OFFLINE=true cargo test --locked --offline --lib -- learning_` -> **PASS** (18 passed; 0 failed; `logs/p01-r2-tests-learning.txt`)
  - `SQLX_OFFLINE=true cargo test --locked --offline --lib -- --test-threads=4 department_context_ agent_history workflow_classify_ department_workspace_ every_workspace_write_refuses_a_cross_origin_cookie_post` -> **PASS** (226 passed; 0 failed; 3 ignored; `logs/p01-r2-tests-affected.txt`)
  - `generated_css_is_current` (`tailwindcss` CLI) -> **NOT EXERCISED** (`node_modules/` absent; independent static audit confirmed all 67 classes exist in `assets/app.css`)
- **R1 findings resolved in R2:**
  - `FBL-P01-B1-R1-F1`: Added `LearningOwnerScope` (`Department` / `Desk` / `Workflow`), enforced inside `writes::load_and_lock_existing_scope_on` (404 on mismatch), wired from all 6 nested UI handlers in `routes/learning/ui.rs`, tested in `learning_authority_and_level_redaction` and `learning_http_views_and_json_api`.
  - `FBL-P01-B1-R1-F2`: Added non-locking MVCC `authority::authorize_person_read_on` + `management::authorize_target_read_on` and switched `department_overview`, `desk_overview`, and `workflow_overview` in `persistence/learning/mod.rs` to use it (zero `companies FOR NO KEY UPDATE` locks on reads).
  - `FBL-P01-B1-R1-F3`: Mounted real `learning::router_for::<LearningRouteState>()` + `browser_security` in `learning_tests.rs` testing all 10 JSON API endpoints, all 12 UI HTMX endpoints, cross-tenant 404 on every route, room 404 on `/ui/channels/{room}/learning`, real-router CSRF 403 on all 11 `UI_WRITE_ROUTES`, manager 200 vs non-manager 404 on `/ui/departments/{id}?tab=learning` (`serve_for_tests_with_learning`), and `learning_workflow_tab_renders_learnings_and_orphans` in `authoring/tests.rs`; added active-binding rule + cross-tenant checks in `learning_authority_and_level_redaction`; added ceiling `< 6` exclusion on `ai.classify` and direct `proof_for_test` `NotApplied` -> `Applied` in `learning_model_step_tests.rs`.
  - `FBL-P01-B1-R1-F4`: Made `SupersedeLearning.access_level` `Option<AccessLevel>` (preserving `existing.access_level` when omitted in JSON, tested in `learning_http_views_and_json_api` and `learning_authority_and_level_redaction`), and added `model_only_audience_on` in `preparation.rs` (`prepare_on` fresh/restored and `proof_on`) refusing destination drops below content level with `AppError::KnowledgeRelease` (tested in `learning_model_step_tests.rs`).
  - `FBL-P01-B1-R1-S1`: Normalized whitespace-only labels to `None` in `SupersedeLearning::validate` (tested in both persistence and UI supersede tests).

- **Prior R1 Evidence manifest (`FBL-P01-B1-R1`):** `logs/FBL-P01-B1-R1.evidence.json` (artifact digest `b627265f0031bce68e20e76c7d63f39073275ec84a07b34fbd3f9bfdb264bbef`)
- `cargo fmt --all -- --check && git diff HEAD --check` -> **PASS** (`logs/p01-fmt.txt`)
- `python3 scripts/check-integration-docs.py` -> **PASS** (`logs/p01-integration-docs.txt`)
- `SQLX_OFFLINE=true cargo clippy --locked --offline --all-targets -- -D warnings` -> **PASS** (`logs/p01-clippy.txt`)
- `SQLX_OFFLINE=true cargo test --locked --offline --test source_modules` -> **PASS** (`logs/p01-source-modules.txt`)
- `sqlx migrate run` (fresh DB `open_bots_learning_p01`) -> **PASS** (`logs/p01-migrate.txt`)
- `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` -> **PASS** (`logs/p01-sqlx-check.txt`)
- `SQLX_OFFLINE=true cargo test --locked --offline --lib -- learning_` -> **PASS** (17 passed; 0 failed; `logs/p01-tests-learning.txt`)
- `SQLX_OFFLINE=true cargo test --locked --offline --lib -- --test-threads=4 department_context_ agent_history workflow_classify_ department_workspace_ every_workspace_write_refuses_a_cross_origin_cookie_post` -> **PASS** (226 passed; 0 failed; 3 ignored; `logs/p01-tests-affected.txt`)
- `trail check` -> checked (`logs/p01-trail-check.txt`; 3 lexical-only false-positive hits reviewed)
- `generated_css_is_current` (`tailwindcss` CLI) -> **NOT EXERCISED** (`node_modules/` not installed in checkout; static audit confirmed 0 Tailwind/daisyUI classes in `src/adapters/http/pages/learning.rs` missing from `assets/app.css`)
- **Notable implementation note (`FBL-P01-B1-G1` refinement):** During affected-suite verification, `agent_history_level_private_thread_anchor_keeps_authorized_member_above_public_anchor` caught that calling `memory_steps::read_ceiling_for` in `candidate_on` checked thread audience even on a `PrivateSession` run anchored to a public thread (and threw before `restore_on`). `candidate_on` now computes `context` first and derives `read_ceiling` via `practice_ceiling_on` from the step's actual conversation boundary (`Thread` vs `PrivateSession`/`ChildBranch` vs `ModelOnly`), matching `frozen::audience_on` and leaving live audience refusal to `audience_on`. Also tightened `MAX_AGENT_RUN_PRACTICES_BYTES = 28_200` and `MAX_CLASSIFIER_PRACTICES_BYTES = 19_000` (exact worst-case `agent.run` rendered practices = `27_962` B, `+1` rule = `28_477` B), and split `src/adapters/http/routes/learning/` into `mod.rs`, `api.rs`, `ui.rs`.
