# Phase `p05` Task & Architecture Design (`05-folding-and-effectiveness.md`) — Rev 2 (`FBL-P05-B1-G1` Round 2)

- **Phase:** `p05` (`plan/feedback-learning/05-folding-and-effectiveness.md`)
- **Workstream / Gate:** `FBL-P05-B1` / Architecture Gate `FBL-P05-B1-G1` (Round 2 — addresses `FBL-P05-G1-F1`–`F7` and `FBL-P05-G1-N1`–`N4`)
- **Coordination baseline:** `plan/feedback-learning/COORDINATION.md` rev 5 (pinned at `plan/feedback-learning/phases/p05/docs/logs/FBL-P05-B1-G1-coord-r5.md`)
- **Accepted prior baseline:** `p04` digest `7aaf00002a4ddacd2f0d50a7520613a9269f8fb774ec2ea41866d3be9adeb98e`
- **No backward compatibility (`FBL-I001`):** Edit `migrations/20260817000000_init_schema.sql` in place, verify against a fresh ephemeral PostgreSQL DB (`open_bots_learning_p05`, dropped on exit), and refresh `.sqlx/` via `SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets`.

---

## 1. Schema, Triggers & Retention (`migrations/20260817000000_init_schema.sql`)

### 1.1 `skill_revisions` composite unique key
- Add `CONSTRAINT skill_revisions_company_id_id_key UNIQUE (company_id, id)` on `public.skill_revisions` so tenant-scoped composite foreign keys from `run_practices` and `learnings.folded_into` enforce same-company ownership at the database level.

### 1.2 `public.run_practices` (Batch A #1)
- New table recording every learning and skill revision followed by a prepared workflow execution:
  - `id uuid DEFAULT gen_random_uuid() NOT NULL PRIMARY KEY`
  - `company_id uuid NOT NULL`
  - `run_id uuid NOT NULL`
  - `execution_id uuid NOT NULL`
  - `learning_id uuid`
  - `skill_revision_id uuid`
  - `layer text NOT NULL` — `CHECK (layer IN ('department', 'desk', 'step', 'agent'))`
  - `created_at timestamptz DEFAULT clock_timestamp() NOT NULL`
- Foreign keys:
  - `run_practices_execution_fk`: `(company_id, run_id, execution_id) REFERENCES public.workflow_executions(company_id, run_id, id) ON DELETE CASCADE`.
  - `run_practices_learning_fk`: `(company_id, learning_id) REFERENCES public.learnings(company_id, id) ON DELETE CASCADE`.
  - `run_practices_skill_revision_fk`: `(company_id, skill_revision_id) REFERENCES public.skill_revisions(company_id, id) ON DELETE CASCADE`.
- Constraints & indexes:
  - `run_practices_target_xor`: `(learning_id IS NOT NULL AND skill_revision_id IS NULL) OR (learning_id IS NULL AND skill_revision_id IS NOT NULL)`.
  - `run_practices_exec_learning_uidx`: `UNIQUE (company_id, run_id, execution_id, learning_id) WHERE learning_id IS NOT NULL`.
  - `run_practices_exec_skill_rev_uidx`: `UNIQUE (company_id, run_id, execution_id, skill_revision_id) WHERE skill_revision_id IS NOT NULL`.
  - `run_practices_exec_idx`: `(company_id, run_id, execution_id)`.
  - `run_practices_learning_recent_idx`: `(company_id, learning_id, created_at DESC, run_id DESC) WHERE learning_id IS NOT NULL`.
  - `run_practices_skill_rev_recent_idx`: `(company_id, skill_revision_id, created_at DESC, run_id DESC) WHERE skill_revision_id IS NOT NULL`.

### 1.3 `public.learnings.folded_into` & Trigger Updates (`FBL-P05-G1-F1`)
- Add `folded_into uuid` column to `public.learnings`:
  - `CONSTRAINT learnings_folded_into_fk FOREIGN KEY (company_id, folded_into) REFERENCES public.skill_revisions(company_id, id) ON DELETE SET NULL (folded_into)` — column-scoped `ON DELETE SET NULL (folded_into)` so deleting a skill clears ONLY `folded_into` and never attempts to null `company_id` (`NOT NULL`).
  - `CONSTRAINT learnings_folded_into_state_check CHECK (folded_into IS NULL OR (state = 'retired'::text AND retired_reason = 'folded'::text))`.
- Update `public.guard_learning_immutability()` (`migrations/20260817000000_init_schema.sql:L24095-L24111`):
  - On `OLD.state = 'retired'`: permit an update **ONLY** when `OLD.retired_reason = 'folded'`, `NEW.folded_into IS NULL`, `OLD.folded_into IS NOT NULL`, `to_jsonb(NEW) - 'folded_into' = to_jsonb(OLD) - 'folded_into'`, and `NOT EXISTS (SELECT 1 FROM public.skill_revisions WHERE company_id = OLD.company_id AND id = OLD.folded_into)` (allows ONLY the Postgres `ON DELETE SET NULL (folded_into)` cascade when the referenced skill revision has been deleted; rejects any manual edit to retired learnings).
  - On `OLD.state = 'active'` transitioning to `NEW.state = 'retired'`: exclude `'folded_into'` alongside `'state'`, `'retired_at'`, `'retired_by'`, `'retired_reason'` in the immutability comparison, AND enforce `(NEW.retired_reason = 'folded') = (NEW.folded_into IS NOT NULL)` (every `'folded'` retirement MUST supply a live `folded_into` revision ID; non-folded retirements MUST leave `folded_into IS NULL`).
- Update `public.guard_learning_insert()` (`L24073-L24087`):
  - When `NEW.replaces_id IS NOT NULL`: continue requiring same `company_id`, same `scope`, same `department_id`, same `channel_id`, same `workflow_id`, and same `kind`. For `NEW.scope = 'step'`, permit `replaced.step_key IS DISTINCT FROM NEW.step_key` (so workflow-publish `Move { to_step }` and manual orphan moves can supersede step learnings onto the target `step_key` within the same `workflow_id` and `kind`); for non-step scopes, `step_key` is already `NULL` on both rows.

### 1.4 `public.workflow_versions.practice_moves` (`FBL-P05-G1-F5`)
- Add `practice_moves jsonb DEFAULT '[]'::jsonb NOT NULL` to `public.workflow_versions` with `CONSTRAINT workflow_versions_practice_moves_array CHECK (jsonb_typeof(practice_moves) = 'array'::text)`.
- Persists the canonical sorted `practice_moves` array applied during `publish_on`, restored in `VersionRow::restore()` (`src/adapters/persistence/workflow/rows.rs`) so idempotent publish retries verify exact `PublishDraft::equivalent` matches.

### 1.5 Retention & `PREPARED_AGENT_VERSION`
- `PREPARED_AGENT_VERSION` remains `11` (`PreparedAgent` JSON shape is unchanged).
- `storage_retention_eligible.sql` already protects `learnings.decision_id`, `learnings.pass_run_id`, `skill_revisions.decision_id`, and `learning_signals` claimed pass runs. `run_practices` cascades with `workflow_executions` so it never blocks retention.

---

## 2. Batch A — Recording `run_practices` & Recent Use Views

### 2.1 Transactional write & ambiguity proof of `run_practices` (`FBL-P05-G1-F2`)
- Shared helper `record_run_practices_on(tx, scope, practices: &PreparedPractices, skills: &PreparedSkills)`:
  - Inserts every `PracticeGroup` entry (`Company`/`Department` -> `"department"`, `Desk` -> `"desk"`, `Step` -> `"step"`) into `run_practices` (`learning_id = entry.id`, `skill_revision_id = NULL`) with `ON CONFLICT DO NOTHING`.
  - Inserts every `PreparedSkill` in `skills.items` (`SkillLayer::Department` -> `"department"`, `Desk` -> `"desk"`, `Step` -> `"step"`, `Agent` -> `"agent"`) into `run_practices` (`learning_id = NULL`, `skill_revision_id = item.revision_id`) with `ON CONFLICT DO NOTHING`.
- Write points:
  - **Tools (`agent.run`) path:** inside `agent_history/frozen.rs::freeze_on`, in the exact same transaction that writes `agent_history_exchanges.frozen_preparation` (never re-written on `restore_on` replay).
  - **ModelOnly (`ai.classify`, `decision.agent`) path:** inside `agent_history/preparation.rs::prepare_on` (when `restore_model_only_on` is `None`, right before `End::Commit`): `DELETE FROM run_practices WHERE company_id = $1 AND run_id = $2 AND execution_id = $3` followed by `record_run_practices_on(...)`.
- **`Attempt::Ambiguous` consistency in `proof_on` (`FBL-P05-G1-F2`):**
  - In `agent_history/preparation.rs::proof_on` when `candidate.context.is_none()` and `restore_model_only_on` is `None`: whenever `candidate.prepared.practices()` or `candidate.prepared.skills().items` is non-empty, query `run_practices` for `(company_id, run_id, execution_id)` and verify its exact `(Option<Uuid> learning_id, Option<Uuid> skill_revision_id, String layer)` set matches `candidate.prepared`. If it does not match (e.g., `prepare_on` rolled back with 0 rows or committed a different set before a concurrent edit), return `Ok(Evidence::NotApplied)` so `WriteBound` retries `prepare_on` cleanly.

### 2.2 Run view readers (`src/adapters/persistence/workflow/run_views.rs`, `FBL-P05-G1-N1`)
- Update `load_step_practices` to query `run_practices JOIN learnings` (ordered by layer `department -> desk -> step`, `kind`, `created_at`, `id`).
- Update `load_step_skills` to query `run_practices JOIN skill_revisions JOIN skills` for followed skills, reading `withheld` from the frozen prepared doc only when withheld skills exist. Derive `StepSkillsView.mode` from the execution's `ModelStep` kind (`ModelStep::Classify | ModelStep::Decide` -> `SkillRenderMode::Inline`; `ModelStep::AgentRun` -> `SkillRenderMode::OnDemand` iff total followed bytes > `INLINE_SKILL_BYTES`, else `Inline`) (`FBL-P05-G1-N1`).
- `StepView::project` continues clearing both `practices` and `skills` when the viewer's visibility is restricted.

### 2.3 Recent use on learning and skill revision pages (`FBL-P05-G1-F4`)
- Non-locking MVCC read queries (`PracticeRecentUse { run_count: i64, hidden_count: i64, can_open_runs: bool, runs: Vec<RecentPracticeRun> }`):
  - Viewer authorization:
    - For a learning: verify viewer can read the learning's scope AND `viewer.membership.is_owner() || viewer.access_level >= learning.access_level`.
    - For a skill revision: verify viewer can view the skill (`SkillUseCases::get_company` scope).
  - Run visibility & full-table counts (`FBL-P05-G1-F4`):
    - Determine `can_open_runs = viewer_level.membership.is_owner() || viewer_level.membership.is_admin()` (since `/ui/workflow-runs` is company-admin only).
    - Compute total distinct runs (`total_count`) AND accessible distinct runs (`run_count`) across ALL `run_practices` rows for that `learning_id` / `skill_revision_id` (not post-`LIMIT`!), filtering accessibility by **BOTH**:
      1. Clearance: `viewer_level.membership.is_owner() || run.content_level <= viewer_level.access_level`, AND
      2. Association/channel visibility: `viewer_level.membership.is_owner() || viewer_level.membership.is_admin() || (run.channel_id IS NOT NULL AND public.channel_visible_to_user($viewer, $company, run.channel_id))` (or using the same SQL association/unit access predicate as `review_view.rs::resolve_source_visibility_on` for runs with channels/principals, so private/cross-unit runs are never counted as accessible or named!).
    - `hidden_count = total_count - run_count`.
    - Fetch the latest 10 accessible runs (up to 5 per revision on the skill page), rendering clickable `/ui/workflow-runs?company_id={company_id}&run_id={run_id}` links **ONLY** when `can_open_runs == true` (for non-admins, render plain text workflow title + run state/timestamp with no broken admin-only href!).
- UI integration:
  - Learning pages (`pages/learning.rs`, `routes/learning/`): expandable `<details>` / HTMX lazy-loaded fragment `GET /ui/learnings/{learning_id}/usage?company_id=...`.
  - Company skill page (`pages/company_skills.rs`, `routes/skill_library.rs`): revision history rows display `Used in N runs` + expandable latest accessible runs per revision.

---

## 3. Batch B — Folding Learnings into Skills & Batch C — Effectiveness

### 3.1 `learning.gather` updates (`gather.rs`, `registry/learning.rs`, `FBL-P05-G1-F7`, `FBL-P05-G1-N2`)
- **Expanded scope discovery:** In addition to department D, all desks of D, and steps referenced by claimed signals, also discover active step scopes of workflows actively bound to desks of D that currently have active learnings.
- **`fold_due` & `fold_skills`:**
  - Every cap entry in `gather.output.caps` carries `"fold_due": bool` (`used * 4 >= cap * 3`):
    - `caps.department_rules.fold_due`
    - `caps.department_chain.fold_due`
    - `caps.desks[].fold_due`
    - `caps.steps[].rules.fold_due` and `caps.steps[].examples.fold_due` (and `caps.steps[].fold_due = rules.fold_due || examples.fold_due`).
  - `gather.rs::minimal_output()` (`busy` / `empty`) includes `"fold_due": false` on `department_rules` and `department_chain`, plus `"fold_skills": []` so every state validates identically against `gather_contract()`.
  - When `claimed.is_empty()` AND NO scope in D has `fold_due == true`, return `"state": "empty"`. When `claimed.is_empty()` AND at least one scope has `fold_due == true`, proceed with `"state": "ready"` so capped/near-cap scopes get a fold proposal on their next pass.
  - For scopes where `fold_due == true`, populate `fold_skills[]` on `gather` output listing attached layer skills on that scope filtered by `unit_reaches(company, scope_anchor_dept, skill.unit_id)` AND tagged with `"editable": bool` (`skill.unit_id == dept_id`, i.e., owned by D or a unit D manages — only including editable skills in `fold_skills` so the analyst never targets an uneditable ancestor/root skill that `apply_fold_on` would refuse!) (`FBL-P05-G1-N2`). Each entry has `{scope, skill_id, slug, name, description, revision_id, revision_number, instructions}`.
- **Effectiveness metrics (Batch C #1–2):**
  - Batched SQL over `run_practices` for all gathered active learnings:
    - `runs_with`: `COUNT(DISTINCT run_id)` in `run_practices` over the last 30 days (`created_at >= clock_timestamp() - interval '30 days'`).
    - `signals_after`: `COUNT(DISTINCT sig.id)` of signals claimed by this pass (`sig.id = ANY($claimed_ids)`) whose `sig.run_id` appears in `run_practices` for that `learning_id`.
    - `idle`: `bool`, `true` iff `learning.created_at < clock_timestamp() - interval '90 days'` AND the learning's scope had `0` runs (`department`: any `workflow_runs` on a channel of that department; `desk`: any `workflow_runs` with `channel_id = desk_id`; `step`: any `workflow_executions` with `workflow_id` & `step_id = step_key`).
  - Include `runs_with`, `signals_after`, and `idle` on every entry in `gather.output.learnings[]`.

### 3.2 Analyst, `learning.apply`, & template contracts (`learning-review.yaml`, `registry/learning.rs`, `FBL-P05-G1-F7`, `FBL-P05-G1-N4`)
- **`sources` for idle retire proposals (`FBL-P05-G1-F7`):**
  - Update `learning_change_schema()`, `learning-review.yaml` (`propose` and `review` `data_schema`), `apply.rs::parse_change`, and `routes/workflows/decisions.rs` so `sources` has `minItems: 0` in JSON Schema while runtime validation enforces:
    - `op == "retire"` allows `sources` to be empty (`0..=25`) so idle learnings (>90d, 0 runs) can be proposed for retirement with no new feedback signal.
    - `op IN ("add", "edit", "move_up")` still strictly requires `sources.len() >= 1`!
- **`reason` on `learning_change_schema()` (`FBL-P05-G1-F7`):**
  - Add optional `"reason": {"anyOf": [{"type": "string", "maxLength": 64}, {"type": "null"}]}` to `learning_change_schema()` so cap-reached adds routed to `needs_review` carry `"reason": "fold_needed"` without violating `additionalProperties: false`.
- **`folds` schema & template routing (`FBL-P05-G1-F7`):**
  - Add `learning_fold_schema()` to `registry/learning.rs`:
    - `scope`: `learning_scope_schema()`
    - `target`: `oneOf`:
      - `{"kind": "existing", "skill_id": uuid, "expected_revision_id": uuid}`
      - `{"kind": "new", "slug": slug, "name": string(1..=120), "description": string(1..=500)}`
    - `instructions`: `string` (`1..=16384` UTF-8 bytes)
    - `absorbs`: `array` of `1..=20` `uuid`s
    - `rationale`: `string` (`<= 1000`)
    - optional UI/review metadata fields (`keep`, `scope_label`, `skill_name`, `current_instructions`, `max_absorbed_level`, `digest`).
  - `propose.data_schema` requires `[changes, folds, handled, notes]` (`folds`: `maxItems: 2`). Guidance updated: *"Choose `propose_changes` if you propose 1..20 changes OR 1..2 folds; otherwise choose `nothing_to_change`."*
  - `learning.apply` input schema adds optional `folds` (`array`, `maxItems: 2`, defaults to `[]` if omitted); output schema adds `applied_folds`, `needs_review_folds`, `refused_folds`.
  - `learning-review.yaml`:
    - `apply_auto` passes `folds: {ref: /steps/propose/output/data/folds}`.
    - `check` routes to `done` ONLY when BOTH `needs_review == []` AND `needs_review_folds == []`; otherwise `needs_review -> review`.
    - `review.proposal` includes `folds: {ref: /steps/apply_auto/output/needs_review_folds}` and `notes: {ref: /steps/propose/output/data/notes}`.
    - `review.data_schema` requires `[items, folds]` (`folds` `minItems: 0`, `maxItems: 2`), AND `parse_learning_review_form` always emits `"folds": [...]` (including `"folds": []` on `reject`!).
    - `apply_review` passes `folds: {default: [{ref: /steps/review/output/data/folds}, {literal: []}]}` alongside `changes` and `approval_step: review`.
- **`notes` schema (Batch E + Batch B5):**
  - `notes` (`maxItems: 5`) accepts `oneOf`: plain `string` (`1..=500`) OR structured object `{"text": string(1..=500), "workflow_id": uuid?, "step_key": string?}`.
- Bump `CONTRACT_REVISION` / update `templates::`, `workflow_registry_`, and `docs/workflow-language-v1.md` (`FBL-P05-G1-N4`).

### 3.3 Transactional fold execution (`apply_fold_on`) & Concurrency (`FBL-P05-G1-F3`)
- Shared atomic helper `apply_fold_on` in `src/adapters/persistence/learning/fold.rs`, invoked by:
  1. `learning.apply` (`approval_step` present -> `decision_id = Some(decision_id)`, `actor = submitter_user_id`, `actor_level = submitter_level`), inside a `SAVEPOINT` per fold so a `learning.changed` refusal rolls back only that fold cleanly.
  2. Manual `LearningUseCases::fold` (`decision_id = None`, `actor = manager_user_id`), inside `management::begin` -> `authorize_target_on` (acquires `companies FOR NO KEY UPDATE` + member/principal locks) -> target lock (`departments` / `channels` / `workflow_definitions`).
- **Scope locks & authorization (`FBL-P05-G1-F3`):**
  - In `learning.apply`, include step-scoped `folds` in `collect_referenced_workflows(&changes, &folds)` BEFORE `acquire_scope_locks_on`.
  - In `learning.apply` reviewed mode: verify `user_manages_scope_on(tx, approval.submitter_user_id, scope.company, &fold.scope)` (matching `apply.rs:L369-L379`).
  - In `learning.apply` unreviewed mode (`apply_auto`):
    - **Every valid fold ALWAYS routes to `needs_review_folds`** (NEVER auto-applied, regardless of mode!).
    - Enforce `absorbed.access_level <= read_ceiling` for every learning in `fold.absorbs` (refusing if any absorbed learning exceeds `read_ceiling`) and raise `raised_level = raised_level.max(absorbed.access_level)` so `apply_auto` never leaks higher-clearance learning text into the review proposal (`FBL-P05-G1-F3`).
    - Cap-reached `add` in `auto` mode routes to `needs_review` with `"reason": "fold_needed"` and retains its source signals in `needs_review_signal_ids`.
- **Global lock order inside `apply_fold_on` (`FBL-P05-G1-F3`):**
  - Caller holds `companies FOR NO KEY UPDATE` -> `departments` / `channels` / `workflow_definitions`.
  - Lock `skills FOR UPDATE` **FIRST** (when `target = existing`, matching `skill.rs::delete_company:L914` lock order!), **BEFORE** any row lock on `layer_skills` or `learnings`!
  - Then verify `(scope, skill_id)` exists in `layer_skills`, verify `require_unit_management_on(tx, actor, company, skill.unit_id)` (prevents a child-dept manager from overwriting an ancestor/root skill they attached via `unit_reaches`!), verify `skills.current_revision_id == expected_revision_id` (else `learning.changed`), and run `check_revision_layer_constraints_on` (enforcing `required_tools = []` and 4 KiB model-only step cap across all workflow versions + draft!).
  - For `target = new`: determine owning `unit_id` (department D for dept/desk scopes; workflow's `COALESCE(managing_department_id, root_dept)` for step scopes), enforce `require_unit_management_on(tx, actor, company, owning_unit_id)`, verify `layer_skills` count < 8 and 4 KiB model-only step cap if step scope!
  - Then lock `learnings WHERE company_id = $1 AND id = ANY($absorbs) ORDER BY id ASC FOR UPDATE`:
    - Verify unique `absorbs` (`1..=20`), every ID exists in `company_id`, matches `scope`, and currently has `state = 'active'` (else refuse WHOLE fold with `learning.changed`).
    - Verify `actor_level.membership.is_owner() || actor_level.access_level >= max_absorbed_level`.
  - Write the new `skill_revisions` row (with `decision_id`) — or new `skills` + `skill_revisions` #1 + compacted `layer_skills` attachment — and update `skills.current_revision_id`.
  - Retire all absorbed learnings atomically with `state = 'retired'`, `retired_reason = 'folded'`, `folded_into = $new_revision_id`, asserting `rows_affected == absorbs.len()`.
- **Manual Fold UI & Cap-reached Link (`Batch B #4`, `FBL-P05-G1-N3`):**
  - When manual add fails with `CAP_REACHED_CODE` or `CHAIN_CAP_REACHED_CODE`, `pages/learning.rs` renders the error alert WITH a direct link/button **Fold learnings into a skill** pointing to the scope's fold panel (`GET /ui/{departments|channels|workflows}/{id}/learnings/fold?company_id=...`).
  - Manual fold routes (`GET/POST /ui/departments/{id}/learnings/fold`, `/ui/channels/{id}/learnings/fold`, `/ui/workflows/{id}/learnings/fold`, plus JSON `POST /api/companies/{company_id}/learnings/fold`). All new UI POST routes are added to `UI_WRITE_ROUTES` (`routes/learning/mod.rs`) for CSRF test coverage (`FBL-P05-G1-N3`).

### 3.4 Review view updates (`review_view.rs`, `workflow_decision/forms.rs`, `routes/workflows/decisions.rs`, `FBL-P05-G1-F4`, `FBL-P05-G1-N3`)
- **Effectiveness counts (Batch C #3):** For every `edit` or `retire` item in `LearningReviewView`, compute live from DB (`run_practices` + `learning_signals` for the pass run): `runs_with` (last 30d), `signals_after`, and `idle`. Render `Followed in {runs_with} runs (30d) · {signals_after} signals after` (plus `Idle (>90d)` badge when `idle`).
- **Fold items on review view:** Render each proposed fold with target skill name (or new skill slug), `diff_block` vs current instructions for existing skills, clearance-gated list of absorbed learnings, warning if `max_absorbed_level > 0`, `keep` checkbox, editable instructions textarea, and validate kept folds in `learning_review_approvable` (`forms.rs`) (`FBL-P05-G1-N3`).
- **Structural notes & Open draft (Batch E, `FBL-P05-G1-F4`):**
  - Project each note as `LearningReviewNote { index, text, workflow_id, step_key, open_draft_href: Option<String> }`.
  - Compute `open_draft_href` ONLY when `workflow_id` is present AND `administration::management_role_on(tx, viewer.user_id(), company, ManagementTarget::Definition(wf)).await?.is_some()`.
  - Full-page URL (not bare HTMX fragment!): `/ui/workflows?company_id={company_id}&workflow_id={wf}&tab=editor&note_decision_id={decision_id}&note_index={index}` (adding `note_decision_id: Option<Uuid>` and `note_index: Option<usize>` to `WorkspaceQuery` in `routes/workflows/ui/authoring/mod.rs`).
  - When loading the note in the workflow editor: call `state.decisions().read_decision(...)` to verify the viewer is authorized to read that decision AND `!view.payload_restricted` AND the requested note at `note_index` has `note.workflow_id == Some(workflow_id)`, then display it in a read-only banner beside the draft editor (never editing workflow source automatically).

---

## 4. Batch D — Steps That Disappear in a New Version (`FBL-P05-G1-F5`, `FBL-P05-G1-F6`)

### 4.1 Shared model-step & label extractor (`FBL-P05-G1-F6`)
- Single shared helper `extract_model_step_labels(source: &Value) -> BTreeMap<String, ModelStepDescriptor>` (`step_type: ModelStep`, `labels: BTreeSet<String>`):
  - `ModelStep::Classify` (`ai.classify`): extracts `with.output_schema.literal.enum` strings (matching `learning_steps/mod.rs:L310-L342`).
  - `ModelStep::Decide` (`decision.agent`): extracts `routes.choices` keys (matching `decisions.rs:L165-L211` and `practices.rs:L219`).
  - `ModelStep::AgentRun` (`agent.run`): empty labels (`rules` only).
- Used uniformly across:
  1. Disappearing-step analysis on the publish view,
  2. `apply_publish_practice_moves_on` in `definitions::publish_on`,
  3. `load_practices_on` during step preparation (`practices.rs`),
  4. Orphaned step-learning partitioning on the workflow page (`pages/learning.rs` / `routes/learning/`).

### 4.2 `practice_moves` on the shared publish path (`definitions::publish_on`, `FBL-P05-G1-F5`, `FBL-P05-G1-F6`)
- Canonical `PracticeMove` (`from_step: String`, `action: PracticeMoveAction::{ Move { to_step: String }, Retire }`), normalized by sorting by `from_step`:
  - Added to `PublishDraft` (`src/application/workflow/lifecycle/contracts.rs`, default empty vec), persisted in `workflow_versions.practice_moves`, restored in `VersionRow::restore()`, compared canonically in `PublishDraft::equivalent`.
  - In `routes/workflows/definitions.rs::publish_draft`: fold canonical `practice_moves` into the `version` `keyed_id` hash when non-empty (preserving the exact existing hash input when `practice_moves.is_empty()` so all existing publish idempotency tests keep identical version IDs!).
- Execute `apply_publish_practice_moves_on(tx, company, workflow_id, actor, draft.source(), &request.practice_moves)` inside `definitions::publish_on` (under `companies FOR NO KEY UPDATE`, locking `workflow_definitions FOR UPDATE` FIRST, right BEFORE `check_workflow_publish_step_skills_on` and `insert_version`):
  - Validate `practice_moves` upfront:
    - Reject duplicate `from_step`.
    - Reject any overlap between the set of `from_step`s and the set of `to_step`s (no chained moves `A -> B` and `B -> C` or self-moves `A -> A`).
    - For `Move { to_step }`: require `from_step` is NOT present as a model step in the new draft (or if `from_step` is still present, reject `Move` with `BadRequest` since only removed steps move), and require `to_step` IS a model step in the new draft.
  - Lock all affected `layer_skills` rows and active step `learnings` rows across all `from_step` and `to_step` keys (`ORDER BY id ASC FOR UPDATE`) to prevent partial writes and enforce cumulative caps when multiple `from_step`s converge on one `to_step`!
  - For `Move { to_step }`:
    - For every active `example` learning on `from_step`: verify `to_step` supports examples (`ModelStep::Classify | ModelStep::Decide`) AND `to_step.labels` contains `learning.label`; otherwise refuse the ENTIRE publish with `AppError::BadRequest("learning.label_missing: ...")`!
    - Enforce cumulative step rule cap (10) and example cap (20) on `to_step` across existing + all converging `from_step`s (`CAP_REACHED_CODE` if exceeded).
    - Supersede each active learning on `from_step`: retire old (`retired_reason = 'superseded'`, `retired_by = actor`) and insert new active row on `to_step` (`replaces_id = old.id`, same `kind`, `text`, `label`, `access_level`, `origin = 'manual'`, `created_by = actor`).
    - Re-point `layer_skills` from `from_step` to `to_step` (deduplicating skills already attached to `to_step`, enforcing cumulative `<= MAX_LAYER_SKILLS_PER_TARGET (8)` on `to_step`, compacting positions `0..count-1`).
  - For `Retire` (`FBL-P05-G1-F6`):
    - If `from_step` is removed from the new draft (`!new_model_steps.contains_key(from_step)`): retire ALL active step learnings on `from_step` (`retired_reason = 'orphan_retired'`) and delete all `layer_skills` on `from_step`.
    - If `from_step` is STILL present in the new draft (label-only removal!): retire **ONLY** active `example` learnings on `from_step` whose `label` is NOT in `new_model_steps[from_step].labels` (`retired_reason = 'orphan_retired'`), preserving all valid rules, valid examples, and step skills on `from_step`!
  - Immediately after `apply_publish_practice_moves_on`, `check_workflow_publish_step_skills_on` validates the 4 KiB model-only cap on the new draft including all moved step skills.

### 4.3 Orphaned step learnings & skills (Batch D #3)
- **Step preparation (`practices.rs`):** Pass `allowed_labels: Option<&BTreeSet<String>>` from `extract_model_step_labels` (using `facts.bundle`'s compiled definition for `facts.step`) into `load_practices_on`; an `example` learning is included ONLY when `allowed_labels` contains its `label`. Learnings on a removed `step_key` or removed label remain `state = 'active'` and are not rendered, and automatically apply again if a later published version restores that `step_key`/label.
- **Workflow page & Publish view:**
  - Publish panel (`pages/workflow_authoring/mod.rs` & `routes/workflows/ui/authoring/mod.rs`) lists disappearing steps/labels with per-step actions (`Leave orphaned` | `Move to <step>` for removed steps | `Retire` / `Retire removed-label examples`).
  - Workflow Learnings tab (`pages/learning.rs`, `routes/learning/`) and Step Skills panel (`pages/layer_skills.rs`, `routes/layer_skills.rs`) visibly partition orphaned step learnings/skills with the exact explanation (*"stay active and apply again if a later version restores the step key/label"*) plus inline Move and Retire/Detach actions (all new POST routes added to `UI_WRITE_ROUTES`).

---

## 5. Planned Verification & Focused Checks

- Fresh `sqlx migrate run` on ephemeral DB `open_bots_learning_p05` (dropped on exit) + `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`.
- `cargo fmt --check && git diff HEAD --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline --test source_modules`, static CSS class audit vs `assets/app.css` (`0` missing classes; Tailwind/Playwright CLIs marked `NOT EXERCISED` per `FBL-N002`), `node --check` on modified `.mjs` scripts.
- Focused DB tests (`learning_fold_*` + regressions):
  1. `learning_fold_retires_absorbed_and_writes_one_revision` (reviewed existing-skill + new-skill fold, `decision_id` set, `folded_into` set, never auto-applies, cross-unit ancestor skill overwrite refused, skill deletion clears `folded_into` via `ON DELETE SET NULL (folded_into)` without deleting retired learning or failing!).
  2. `learning_fold_races_manual_retire_refused_whole` (`Barrier` concurrent race -> `learning.changed`).
  3. `learning_fold_races_skill_edit_refused_whole` (`Barrier` concurrent race -> `learning.changed`).
  4. `learning_fold_manual_fold_and_cap_link` (manual fold without decision, manual add at cap links to Fold, auto-mode add at cap routes to `needs_review` with `reason = "fold_needed"`).
  5. `learning_fold_run_practices_matches_prepared_and_recent_use_scoping` (`Tools` + `ModelOnly` `run_practices` exactness + cascade + clearance/channel/admin recent-use scoping).
  6. `learning_fold_effectiveness_counts_idle_and_review_view` (`runs_with` 30d, `signals_after`, `idle` > 90d with empty `sources` retire proposal, `fold_due` at 75% including 0-signal pass readiness, review view effectiveness counts + fold diff + viewer-gated `Open draft` note).
  7. `learning_fold_publish_moves_retires_label_missing_and_orphan_restoration` (publish `practice_moves`: Move supersedes learnings + re-points skills, label-only Retire preserves valid rules/skills, `learning.label_missing` on `ai.classify` AND `decision.agent`, converging moves cap check, idempotent retry equivalence, unmoved orphans stay active/unrendered and apply again when restored).
  - Regressions: `learning_pass_`, `learning_`, `layer_skill_`, `skill_revision_`, `workflow_definitions`, `definitions::`, `templates::`, `workflow_registry_`, `workflow_decision`, `agent_history_preparation_`.

---

## 6. Implementation status & workflow (session 2 — Claude Code, 2026-12-15)

- **Status (2026-12-15):** accepted in phase (`FBL-P05-B1-R3` PASS, digest `4cbe3e17…7f52`).
- **Workflow:** `implement-opus-reviewed-2_4` (Claude Code), continuing session 1 (`implement-neon-reviewed-2-4`, Antigravity root `ddae2b0c-4a52-4aee-b854-8f0a7c58a613`, Gemini 4 Neon High author). Session-1 transcript is read-only reference.
- **Root = Author (A):** Claude Code session `0c991ea6-e25d-4972-8020-3f51d09f26b0`, model Opus 5.5 (`claude-opus-5-5`). Effort **unverified**: routed through a per-turn effort proxy (`caveman-auto`); user confirmed root acts as A (2026-12-15). Reviewer (B): fresh `general-purpose` subagent, `model: fable`, `effort: medium` (agent ID recorded in HANDOFF when spawned).
- **Context:** `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` unset; user chose default auto-compaction (75% target not enforced).
- **Worktree/branch:** `/Users/mac02/dev/openbot`, `main`, HEAD `2a208483`. Phases p01–p05 are all uncommitted on top of HEAD; p01–p04 accepted (digests in `COORDINATION.md`). Preserved pre-existing work: everything accepted through p04 digest `7aaf0000…`.
- **p05 batch scope (files edited in p05, reconstructed from session-1 edit calls after gate PASS):** `plan/feedback-learning/phases/p05/docs/logs/FBL-P05-B1-R2-files.txt`, plus `.sqlx/` regeneration and session-2 corrections below.
- **Implementation:** Batches A–E implemented in session 1 (`FBL-P05-B1`). Focused DB run `FBL-P05-B1-R1-db-tests.txt`: 117 passed / 68 failed — retained as FAIL evidence.

### 6.1 Session-2 corrections to `FBL-P05-B1-R1` failures

| Failure | Cause | Fix |
| --- | --- | --- |
| 66 tests panicked loading shipped templates (`syntax.mapping` at `/steps/apply_review/with/folds/default`) | `learning-review.yaml` wrote `default:` as a YAML list; the binding grammar is `{default: {ref, value}}` (`docs/workflow-language-v1.md:31`). | `apply_review.with.folds` is now a plain `{ref: /steps/review/output/data/folds}`: `review.data_schema` requires `folds` (`required: [items, folds]`) and both UI parsers emit it, so the ref always resolves (F7 allowed either option). |
| `learning_pass_parse_learning_review_form_handles_approve_drop_and_unblocked_reject` | Test asserted pre-p05 reject payload `{"items": []}`; F7 requires `folds` always emitted, including on reject. | Assertion updated to `{"items": [], "folds": []}`. |
| `learning_model_only_step_isolation_and_examples` (decide variant) | p01 test gave the `decision.agent` step an example labelled `billing`; F6 makes Decide labels = `routes.choices` keys, so it is now an orphan and correctly not rendered. | Test now adds a valid `approve` example too and asserts per variant: Classify renders `billing` only, Decide renders `approve` only (the orphan is withheld). Strengthens, does not weaken, the assertion. |

### 6.2 Acceptance mapping (plan 05 focused checks / acceptance)

| Criterion | Production path | Decisive test | Status |
| --- | --- | --- | --- |
| Fold retires exactly its absorbed learnings and writes one revision; decision_id/folded_into set; cross-unit refused; skill delete nulls `folded_into` only | `learning.apply` → `apply_fold_on` | `learning_fold_retires_absorbed_and_writes_one_revision` | PASS (`logs/FBL-P05-B1-R2-db-tests.txt`) |
| Fold races manual retire → refused whole | concurrent `apply_fold_on` vs retire | `learning_fold_races_manual_retire_refused_whole` | PASS (`logs/FBL-P05-B1-R2-db-tests.txt`) |
| Fold races skill edit → refused | concurrent `apply_fold_on` vs `update_company` | `learning_fold_races_skill_edit_refused_whole` | PASS (`logs/FBL-P05-B1-R2-db-tests.txt`) |
| Manual fold; manual add at cap links to Fold; auto add at cap → `needs_review`/`fold_needed` | `LearningUseCases` fold/add; `apply_auto` | `learning_fold_manual_fold_and_cap_link` | PASS (`logs/FBL-P05-B1-R2-db-tests.txt`) |
| `run_practices` matches prepared document (Tools + ModelOnly), cascades; recent-use scoped by association + clearance | `prepare_agent` / `prepare_on` / `proof_on`; recent-use readers | `learning_fold_run_practices_matches_prepared_and_recent_use_scoping` | PASS (`logs/FBL-P05-B1-R2-db-tests.txt`) |
| Effectiveness counts (`runs_with`, `signals_after`, idle), `fold_due` ≥75%, review view counts/diff/Open draft gating | `learning.gather`; review view | `learning_fold_effectiveness_counts_idle_and_review_view` | PASS (`logs/FBL-P05-B1-R2-db-tests.txt`) |
| Publish moves/retires/label_missing (Classify + Decide)/orphans unrendered; orphan applies again when step key returns; idempotent retry | `definitions::publish_on` | `learning_fold_publish_moves_retires_label_missing_and_orphan_restoration` | PASS (`logs/FBL-P05-B1-R2-db-tests.txt`) |
| Orphaned example withheld from preparation | `load_practices_on` label filter | `learning_model_only_step_isolation_and_examples` (session-2 strengthened) | PASS (`logs/FBL-P05-B1-R2-db-tests.txt`) |
| Existing publication / learning / skill / decision / preparation behaviour unchanged | — | regression filters in §5 | PASS (`logs/FBL-P05-B1-R2-db-tests.txt`) |
| Browser protocols for publish view and review view | Playwright | — | NOT EXERCISED: `node_modules/` absent (`FBL-N002`); static CSS audit + `node --check` instead |

### 6.3 Contract impact (summary)

| Changed contract | Consumers | Disposition / check |
| --- | --- | --- |
| `learning-review.yaml` `apply_review.with.folds` binding | `learning.apply` input contract; `TemplateCatalogue::shipped` loader (`infra/workflow.rs`); all template-loading tests | plain ref; `templates::` + every DB test that loads the catalogue |
| `parse_learning_review_form` output always carries `folds` | `review.data_schema` (`required: [items, folds]`); `apply_review` ref | `teach_form_tests`, `learning_pass_*` reviewed-apply tests |
| Example label validity for `decision.agent` = choice keys | `load_practices_on`, publish `practice_moves`, workflow page orphan partition, teach options | `learning_model_only_*`, `learning_fold_publish_*` |
| `workflow_versions.practice_moves`, `run_practices`, `learnings.folded_into`, trigger changes | init migration; `.sqlx/` | fresh migrate + `sqlx prepare --check` |

### 6.4 Session-2 corrections after `R2-attempt1` (4 `learning_fold_*` failures; attempts 2–10 retained in `logs/`)

**Production fixes (authorization error collapsing, `src/AGENTS.md` "Don't collapse errors into defaults on authorization paths"):**
- `learning/run_practices.rs::viewer_can_see_run_on`: `authorize_association_read(..).is_ok()` turned a database error into "hidden". Now only `NotFound`/`Forbidden` hide; other errors propagate.
- `learning_steps/review_view.rs` signal source restriction: same `.is_ok()` pattern on `authorize_association`; same fix.
- `routes/workflows/ui/authoring/library.rs::load_structural_note`: `.ok()?` on `read_decision` dropped the note on any error. Now returns `AppResult<Option<String>>` (denial → no note, other errors → `?` in the handler); note extraction is the pure `structural_note_text`.

**Test fixes (`learning_fold_tests.rs`; session-1 tests had never passed):**
| Test | Defect in test | Fix |
| --- | --- | --- |
| `…run_practices_matches_prepared_…`, `…publish_moves_…` | Read pass binding/analyst without setting a department mode (pass not provisioned) | Set dept mode `Review` first |
| `…effectiveness_counts_idle_…` | Assumed department cap 10; `MAX_DEPARTMENT_RULES` = 12, so 8 rules = 67% (< 75%) | 9 rules; asserts `is_fold_due(9,12)` and `!is_fold_due(8,12)` |
| same | Reviewer fixture insert named non-existent `capacity` column | Real columns; guard bypassed for this fixture only (`session_replication_role = replica`) |
| `…retires_absorbed_and_writes_one_revision` | Re-submitted proposal display fields (`scope_label`, `digest`, …) refused by `additionalProperties:false` | Submit only `data_schema` fields (as the UI form does); approval digest ignores display fields |
| `…run_practices_…`, `…publish_moves_…` | Invented step inputs `agent_id`/`prompt` (agent selection is by key) | `agent: {literal: <analyst slug>}` + `context`/`output_schema`/`data_schema`; JSON agent replies; workflow `output_schema` string |
| `…run_practices_…` | Expected department rule/skill on the `ai.classify` step — contradicts 01 C1 / 04 (department layers reach `agent.run` only; p01 test asserts "Dept rule must not reach classifier") | Classifier gets its own step rule + step skill; asserts those recorded and department practices **absent** for the classifier |
| `…run_practices_…` recent use | Plain root member cannot read department learnings (`authorize_target_read_on` = management read, same as p01 `department_overview`), and an Ops lead can view the members-only desk | Viewer is an Ops lead at PUBLIC clearance: sees both runs (count 2), then the private run's `content_level` is raised to 3 → count 1 / hidden 1 / no run links |

**Verification gap (recorded):** recent-use hiding by *association alone* (viewer reads the learning but cannot view the run's desk) is not exercised: a department lead can view that unit's members-only desks, so no production viewer combination was found for department scope. A step-learning case (workflow manager without view on a desk in another unit) would exercise it; not built. Clearance hiding and owner/admin link gating are exercised.

**Clippy (`-D warnings`) corrections (attempts 11–12):** `load_practices_on` took 8 arguments → new `learning::PracticeStep { kind, channel_id, workflow_id, step_key, allowed_labels }` (callers: `agent_history/preparation.rs` (production), `learning_fold_tests.rs` ×2, `learning_prompt_tests.rs` ×2 — exhaustive `grep -rn "load_practices_on("`). `viewer_can_see_run_on` takes the `&CandidateRunRow` instead of four of its columns. Test helper `insert_signal` carries `#[allow(clippy::too_many_arguments)]`, as its accepted p03 sibling in `learning_pass_tests.rs` does.

## 7. Correction round `FBL-P05-B1-R3` (B findings `FBL-P05-B1-F1`–`F7`, note `FBL-P05-B1-R2`)

| Finding | Fix | Decisive test |
| --- | --- | --- |
| F1 skill usage skipped skill-view | `run_practices::skill_revision_recent_use` requires management read on the skill's unit (`authorize_target_read_on(Unit(skill.unit_id))`, the `managed_skill` rule); denial → NotFound. Shared by the skill page and `GET …/revisions/{rev}/usage`. | `learning_fold_run_practices_…`: Ops lead OK; MAX-clearance member managing nothing → NotFound (skill revision and department learning) |
| F2 moves/orphans bypass clearance | `fold.rs::require_clearance_for_all` (p01 `writes::require_clearance`, now `pub(super)`) over every learning a publish `practice_moves` directive, orphan move or orphan retire supersedes/retires; refused whole before any write. Orphan retire now locks `layer_skills` then `learnings` (move-path order) and retires by locked ids. | `learning_fold_publish_moves_validation_and_clearance`: PUBLIC lead refused ("access level") on publish retire, orphan move, orphan retire with a level-3 rule; nothing changed; same lead retires PUBLIC orphans; owner retires the restricted one |
| F3 unreviewed folds not scope-bound | `learning_steps::{learnings_in_scope_on, fold_target_in_scope_on}`; `apply_auto` refuses `learning.fold_out_of_scope` unless every absorb is in `fold.scope` and an existing target is attached to that scope and owned by D (gather `fold_skills` predicate). Review view binds absorbed-text and current-instructions lookups to the fold scope (revision must belong to the skill). | `learning_fold_unreviewed_fold_out_of_scope_is_refused_before_review`: foreign absorb + foreign target both refused, no review, foreign text absent from output |
| F4 Batch A evidence | (1) cascade via production `retire_tree` (history payload expired as `agent_history_retention` writes it; replica used only to backdate `finished_at`); (2) exact per-step `run_practices` sets; (3) ModelOnly lost-commit-ack tests through `proof_on` | `learning_fold_run_practices_…` (priv run 2 rows → 0 after retention, pub run 4 kept; exact sets); `learning_model_only_lost_ack_after_rollback_is_not_applied` (`resolved_not_applied`, never `resolved_applied`, zero rows, retry writes exact set); `learning_model_only_lost_ack_after_commit_is_applied_with_exact_rows` |
| F5 dropped gated cases | converging cap / duplicate / overlap publish cases; `structural_note_text` now pure over the proposal (restricted check stays in `load_structural_note`) with unit test | `learning_fold_publish_moves_validation_and_clearance`; `open_draft_note_shows_only_a_learning_review_note_for_this_workflow` |
| F6 unbounded recent use | `MAX_RECENT_USE_CANDIDATE_RUNS = 200` newest distinct runs per learning / per revision in SQL (`row_number` per revision), `PracticeRecentUse.truncated` → page shows "N+"; association decision memoized per `(channel, principal, thread)` | `learning_fold_run_practices_…` asserts `!truncated`; truncation path NOT EXERCISED (needs >200 runs) |
| F7 idle mismatch | `gather::{is_idle, learnings_with_scope_runs_on}` (one SQL for all three scopes) used by gather and review view | `learning_fold_effectiveness_…`: old never-followed dept rule in a department with runs is not idle in gather AND review view (old review logic said idle) |

**Remaining NOT EXERCISED (with reason):** F4(3b) committed preparation followed by a learning change before resolution — the commit gate stalls inside the preparing transaction, so no change can be interleaved between commit and resolution with the existing harness; denied-decision through the full `load_structural_note` route (pure gate unit-tested; denial branch is a 3-arm match); recent-use truncation (>200 runs); association-only hiding (TASK §6.4); Playwright (FBL-N002).

Optional `FBL-P05-B1-S1` items: not taken in this round (non-blocking).
