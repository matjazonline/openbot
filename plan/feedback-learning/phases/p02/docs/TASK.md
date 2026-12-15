# Phase p02 — Capturing feedback when it happens

## Metadata

- **Phase ID:** `p02`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p02/docs`
- **Original requirements:**
  - `/Users/mac02/dev/openbot/plan/feedback-learning/README.md`
  - `/Users/mac02/dev/openbot/plan/feedback-learning/02-capturing-feedback.md`
- **Applicable instructions:**
  - `/Users/mac02/dev/openbot/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/application/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/adapters/persistence/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/adapters/http/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/adapters/http/pages/AGENTS.md`
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/feedback-learning/COORDINATION.md` (last checked rev `2`, applicable plan-wide instructions: `FBL-I001 / r1`, `FBL-I002 / r1`, `FBL-I003 / r1`; cross-phase notices: `FBL-N001`, `FBL-N002`; pinned copy: `logs/FBL-P02-B1-G1-coord-r2.md`)
- **Worktree / branch:** `/Users/mac02/dev/openbot` on `main` (building sequentially on accepted `p01` working tree)
- **Starting commit / baseline:** Base commit `2a208483183cabf58229d4edfda9fd271556113f`, accepted `p01` baseline digest `40c8a19173b3975df3651e7f4f4af5f7032d6deefda81d76a100db93dc1a94a0`; snapshot exclusions: `plan/feedback-learning/COORDINATION.md`, `plan/feedback-learning/phases/p01/docs`, `plan/feedback-learning/phases/p02/docs`
- **Prerequisites:** `p01` (`accepted`, digest `40c8a19173b3975df3651e7f4f4af5f7032d6deefda81d76a100db93dc1a94a0`)
- **Conversation IDs & settings:**
  - Root / Author (A): `ddae2b0c-4a52-4aee-b854-8f0a7c58a613`, Gemini 4 Neon (High)
  - Reviewer (B): `e62ba3fe-146b-415f-b092-21b56799f30a`, fresh Phase `p02` subagent (fallback `gemini-4-neon-high` via `invoke_subagent`, `TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`). Boundary quota check (`agy usage --json` @ 2026-12-14T15:24): `Claude and GPT models` `3p-weekly = 0` (0% remaining, resets `2026-12-20T09:31:20Z`), `3p-5h = disabled`; `Gemini Models` `gemini-weekly = 36%`, `gemini-5h = 55%` -> pre-authorized fallback to Gemini 4 Neon (High).
- **Owned paths / contracts:** `migrations/20260817000000_init_schema.sql`, `.sqlx/`, `src/domain/entities/{learning.rs,agent_capability.rs}`, `src/application/learning/`, `src/application/workflow/{decisions.rs,learning_tools.rs,agent.rs,agent_context.rs,agent_contract.rs,exactness.rs,exactness_tests.rs,publication/types.rs,sample/tools.rs,storage.rs}`, `src/adapters/persistence/{learning/,workflow/{external_audience.rs,learning_signals.rs,learning_tool_checkpoint.rs,channel_call_target.rs,decisions.rs,decisions/read.rs,decision_approvals.rs,decision_tokens.rs,escalations.rs,recovery.rs,agent_history/{preparation,frozen}.rs,authority.rs,resources.rs,storage.rs,storage_retention_eligible.sql},agent_authoring/catalog.rs,agent_publication/tools.rs}`, `src/adapters/workflow_agent/mod.rs`, `src/adapters/http/{pages/{learning.rs,workflow_decision/forms.rs,workflow_authoring/preview.rs},routes/workflows/decisions.rs}`, `src/infra/workflow.rs`, `scripts/tests/workflow-decisions.mjs`.
- **Resources:** Dedicated phase test database `open_bots_learning_p02` (created/migrated/dropped for verification; local dev DB `open_bots_openbot` reset before `cargo sqlx prepare -- --all-targets`).
- **Status:** `accepted` (`FBL-P02-B1-R1` PASS, `FBL-P02-R3`, snapshot `f9e61722a8840c1802d2867285cf215b0b23de50492e3aa7f80f2241a45659c1`)
- **Next action:** Complete — Phase `p02` Reviewer (B) terminated after acceptance; advance to Phase `p03` (`03-analysis-review-and-auto-apply.md`).

## Batch plan

Single cohesive phase batch `FBL-P02-B1` covering Batches A–D of `02-capturing-feedback.md`:
- **Batch A:** `learning_signals` store, `departments.learning_signals_dropped` + Learning page visibility, shared outsider predicate `external_audience::answers_external_on`, pending cap (500/department), and 90-day retention sweep + `storage_retention_eligible.sql` protection.
- **Batch B:** `SubmitDecision.teach: Option<TeachMark>` + `fingerprint()`, transactional capture on first application in `submit_on_typed` across all three branches (business decisions, action/reply approvals, token allowances), and Decision page "Teach this desk" fieldset.
- **Batch C:** `AgentBuiltinTool::ProposeLearning` (`propose_learning`), offered only to `agent.run` on a desk with effective mode != `off`, 3/run limit + text dedup + checkpoint-backed replay idempotency + mid-run mode-off refusal (`learning.not_enabled`), authoring picker + library check.
- **Batch D:** Run failure capture on root runs on desks with learning on inside both `escalations::run_failed_on` (after internal escalation/notification suppression) and `recovery::route_failure` when `final_error -> $end` fails the run (competing settlement vs cancellation yields at most 1 signal).

---

## Architecture Gate: `FBL-P02-B1-G1 / rev 2`

Changes from `rev 1`: resolves `FBL-P02-B1-G1-F1` through `F6` and incorporates the optional test-coverage suggestions.

### D1. Schema (`migrations/20260817000000_init_schema.sql`), pending cap, lock order, and 90-day retention (F2, F3 fixes)

1. **`departments` column addition:**
   - `learning_signals_dropped bigint NOT NULL DEFAULT 0 CHECK (learning_signals_dropped >= 0)`
   - Displayed on the Department Learning section (`src/adapters/http/pages/learning.rs` & `DepartmentLearningSettings`) whenever `> 0` ("N feedback signals dropped since last pass because the 500-signal queue cap was reached."), giving a visible failure signal when the cap is approached (`AGENTS.md`). Reset by the analysis pass in Phase `p03`.
2. **`workflow_decisions` uniqueness support (F2 fix):**
   - Add `CONSTRAINT workflow_decisions_company_run_id_key UNIQUE (company_id, run_id, id)` on `public.workflow_decisions` so `learning_signals` can enforce tenant + run co-membership on `decision_id` with `ON DELETE CASCADE`.
3. **`public.learning_signals` table (F2 fix):**
   - Columns:
     - `company_id uuid NOT NULL`
     - `id uuid NOT NULL PRIMARY KEY`
     - `department_id uuid NOT NULL` (desk's department when captured)
     - `channel_id uuid NOT NULL` (the desk)
     - `run_id uuid NOT NULL` (source run)
     - `workflow_id uuid` (populated when signal names a step, or on step-scoped signals / failures)
     - `step_key text` (1–128 bytes when present)
     - `kind text NOT NULL CHECK (kind IN ('decision_feedback', 'teach', 'suggestion', 'run_failure'))`
     - `decision_id uuid` (populated iff `kind IN ('decision_feedback', 'teach')`)
     - `text text NOT NULL CHECK (btrim(text) = text AND octet_length(text) BETWEEN 1 AND 4096)`
     - `reason text` (required 1–500 chars iff `kind = 'suggestion'`; `NULL` for all other kinds)
     - `scope_hint text CHECK (scope_hint IS NULL OR scope_hint IN ('desk', 'department', 'step'))`
     - `expected_label text CHECK (expected_label IS NULL OR (btrim(expected_label) = expected_label AND octet_length(expected_label) BETWEEN 1 AND 140))`
     - `author jsonb NOT NULL CHECK (public.valid_creation_provenance(author))`
     - `external boolean NOT NULL`
     - `access_level public.access_level NOT NULL DEFAULT 0`
     - `state text NOT NULL DEFAULT 'pending' CHECK (state IN ('pending', 'claimed', 'handled', 'dropped'))`
     - `pass_run_id uuid`
     - `deferrals smallint NOT NULL DEFAULT 0 CHECK (deferrals >= 0 AND deferrals <= 10)`
     - `created_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP`
     - `handled_at timestamptz`
   - Constraints & tenant-scoped composite FKs (**F2 fix**):
     - `UNIQUE (company_id, id)`
     - `FOREIGN KEY (company_id) REFERENCES public.companies(id) ON DELETE CASCADE`
     - `FOREIGN KEY (company_id, department_id) REFERENCES public.departments(company_id, id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED`
     - `FOREIGN KEY (company_id, channel_id) REFERENCES public.channels(company_id, id) ON DELETE CASCADE`
     - `FOREIGN KEY (company_id, run_id) REFERENCES public.workflow_runs(company_id, id) ON DELETE CASCADE` (deleting a run cascades its signals)
     - `FOREIGN KEY (company_id, workflow_id) REFERENCES public.workflow_definitions(company_id, id) ON DELETE CASCADE`
     - `FOREIGN KEY (company_id, run_id, decision_id) REFERENCES public.workflow_decisions(company_id, run_id, id) ON DELETE CASCADE` (enforces same `(company_id, run_id)` and cascades cleanly)
     - `FOREIGN KEY (company_id, pass_run_id) REFERENCES public.workflow_runs(company_id, id) ON DELETE SET NULL (pass_run_id)` (so retiring a Phase 03 pass run via `WorkflowStorageMaintenance::retire_tree` never fails with FK violation once signals are `handled`/`dropped`)
     - Shape CHECKs:
       - `step_key` shape: `step_key IS NULL OR (workflow_id IS NOT NULL AND btrim(step_key) = step_key AND octet_length(step_key) BETWEEN 1 AND 128)`
       - `scope_hint = 'step'` requires `workflow_id IS NOT NULL AND step_key IS NOT NULL`
       - `expected_label IS NOT NULL` requires `kind = 'teach' AND scope_hint = 'step' AND step_key IS NOT NULL`
       - `decision_id` shape: `(kind IN ('decision_feedback', 'teach') AND decision_id IS NOT NULL) OR (kind IN ('suggestion', 'run_failure') AND decision_id IS NULL)`
       - `reason` & suggestion text bound: `(kind = 'suggestion' AND reason IS NOT NULL AND btrim(reason) = reason AND char_length(reason) BETWEEN 1 AND 500 AND octet_length(text) <= 512) OR (kind <> 'suggestion' AND reason IS NULL)`
       - Queue state & `pass_run_id` / `handled_at` shape:
         - `(state = 'pending' AND pass_run_id IS NULL AND handled_at IS NULL)`
         - `OR (state = 'claimed' AND pass_run_id IS NOT NULL AND handled_at IS NULL)`
         - `OR (state IN ('handled', 'dropped') AND handled_at IS NOT NULL)`
   - Indexes:
     - `CREATE UNIQUE INDEX learning_signals_one_decision_idx ON public.learning_signals (company_id, decision_id) WHERE decision_id IS NOT NULL;`
     - `CREATE UNIQUE INDEX learning_signals_one_failure_per_run_idx ON public.learning_signals (company_id, run_id) WHERE kind = 'run_failure';`
     - `CREATE INDEX learning_signals_pending_dept_idx ON public.learning_signals (company_id, department_id, created_at, id) WHERE state = 'pending';`
     - `CREATE INDEX learning_signals_run_suggestions_idx ON public.learning_signals (company_id, run_id, created_at, id) WHERE kind = 'suggestion';`
     - `CREATE INDEX learning_signals_pass_claimed_idx ON public.learning_signals (company_id, pass_run_id) WHERE state = 'claimed';` (for `storage_retention_eligible.sql`)
     - `CREATE INDEX learning_signals_retention_idx ON public.learning_signals (handled_at, id) WHERE state IN ('handled', 'dropped');`
   - Trigger `guard_learning_signal_desk_kind` (`BEFORE INSERT ON public.learning_signals`): refuses insert unless `(company_id, channel_id)` has `kind = 'desk'`.
4. **Capture conditions, pending cap (`500` per department), and verified lock-order invariant (F3 fix):**
   - **Verified lock-order invariant:**
     - `department/archive.rs` (`archive_department_on`) holds `companies FOR NO KEY UPDATE` -> `departments FOR UPDATE` -> `workflow_runs FOR UPDATE`.
     - `submit_on_typed` holds `companies FOR SHARE` (which conflicts with `companies FOR NO KEY UPDATE` in Postgres!) before `workflow_runs FOR UPDATE`.
     - `propose_learning` (`learning_tool_checkpoint.rs`) acquires `companies FOR SHARE` FIRST (matching `submit_on_typed`) before `workflow_runs FOR UPDATE`.
     - `guard_failure::fail_on` already holds `companies FOR NO KEY UPDATE` before `workflow_runs FOR UPDATE`.
     - For worker/wait run-failure paths (`escalations::run_failed_on` / `route_failure`) that lock `workflow_runs FOR UPDATE` without locking `companies`, `learning_signals` uses `DEFERRABLE INITIALLY DEFERRED` on its `(company_id, department_id)` FK (matching `workflow_escalation_cases` at `init_schema.sql:18922`).
     - Inside `capture_signal_on`, **never** execute `SELECT ... FROM departments FOR UPDATE`. Serialize pending-cap accounting per `(company_id, department_id)` with 64-bit `pg_advisory_xact_lock(hashtextextended('learning_signals:' || $1::text || ':' || $2::text, 0))` before checking `COUNT(*) < 500` and either executing `INSERT INTO learning_signals ... ON CONFLICT DO NOTHING RETURNING id` or `UPDATE departments SET learning_signals_dropped = learning_signals_dropped + 1 WHERE company_id = $1 AND id = $2`.
   - Shared helper `capture_signal_on(db, input)` in `src/adapters/persistence/workflow/learning_signals.rs`:
     1. Look up `workflow_runs` (`channel_id`, `workflow_id`, `content_level`, `parent_run_id`) joined with `channels` (`kind`, `department_id`, `access_mode`) where `run.company_id = $1 AND run.id = $2`.
     2. If `channel_id IS NULL` or `channel.kind <> 'desk'`, return `Ok(CaptureOutcome::Skipped)`.
     3. Call `SELECT public.learning_mode_effective($1, $2)` — if `NULL` or `'off'`, return `Ok(CaptureOutcome::Skipped)`.
     4. Compute `external = (channel.access_mode == "public") || external_audience::answers_external_on(db, company, run).await?` (**F1 fix**).
     5. Acquire 64-bit `pg_advisory_xact_lock(hashtextextended('learning_signals:' || $1::text || ':' || $2::text, 0))`.
     6. Count `SELECT COUNT(*)::bigint FROM learning_signals WHERE company_id = $1 AND department_id = $2 AND state = 'pending'`.
     7. If `pending_count >= 500`: `UPDATE departments SET learning_signals_dropped = learning_signals_dropped + 1 WHERE company_id = $1 AND id = $2` and return `Ok(CaptureOutcome::DroppedCap)` (never failing the business run or decision).
     8. Otherwise `INSERT INTO learning_signals ... ON CONFLICT DO NOTHING RETURNING id` and return `Ok(CaptureOutcome::Inserted(id))` (or `CaptureOutcome::Duplicate` if conflict).
5. **90-day retention sweep & active-pass protection (F2 fix):**
   - `src/adapters/persistence/workflow/storage_retention_eligible.sql`: add `AND NOT EXISTS (SELECT 1 FROM learning_signals AS signal WHERE signal.company_id = member.company_id AND signal.pass_run_id = member.id AND signal.state = 'claimed')` so `retire_tree` never retires a pass run while it holds `claimed` signals (which would violate the `claimed => pass_run_id IS NOT NULL` CHECK on `ON DELETE SET NULL`).
   - Add `async fn sweep_learning_signals(&self, limit: u16) -> AppResult<u64>;` to `WorkflowStorageMaintenance` (`src/application/workflow/storage.rs`), implemented in `src/adapters/persistence/workflow/storage.rs` and called in `storage::sweep`:
     - Deletes up to `limit` rows where `state IN ('handled', 'dropped') AND handled_at <= clock_timestamp() - interval '90 days'` in `(handled_at, id)` order.

### D2. Shared outsider predicate (`src/adapters/persistence/workflow/external_audience.rs` — F1 fix)

- Extract the exact SQL query currently in `src/adapters/persistence/workflow/channel_call_target.rs:716` (`answers_external_on`) unchanged into `pub(in crate::adapters::persistence::workflow) async fn answers_external_on(db: &mut PgConnection, company: CompanyId, run: RunId) -> AppResult<bool>`.
- `channel_call_target.rs` calls `super::external_audience::answers_external_on(db, scope.company, scope.run).await` with zero behavioral change (preserving `channel_call_authoring_discovery_lists_callable_public_desks` and gate `AWC-P05-D1 F9`).
- `learning_signals.rs` computes `external = (channel.access_mode == "public") || super::external_audience::answers_external_on(db, company, run).await?`, satisfying `02-capturing-feedback.md` ("`external` is true on a public desk and on a members-only desk that received outside mail, and false on an internal-only thread") while sharing one predicate for message-tree externality.

### D3. Decision feedback and the teach mark (Batch B — F5 fix)

1. **`TeachMark` & `SubmitDecision` (`src/application/workflow/decisions.rs`):**
   - Add:
     ```rust
     #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
     #[serde(rename_all = "snake_case")]
     pub enum TeachScope { Desk, Department, Step }

     #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
     #[serde(deny_unknown_fields)]
     pub struct TeachMark {
         pub scope: TeachScope,
         #[serde(default)]
         pub step_key: Option<String>,
         #[serde(default)]
         pub expected_label: Option<String>,
         #[serde(default)]
         pub note: String,
     }
     ```
   - `SubmitDecision` gains `pub teach: Option<TeachMark>`.
   - `TeachMark::validate()`:
     - Trimmed `note` <= 1024 bytes.
     - `TeachScope::Step` requires non-empty `step_key` (1–128 bytes); `Desk` / `Department` refuse `step_key` or `expected_label`.
     - `expected_label`, if present, trimmed 1–140 bytes.
   - `SubmitDecision::fingerprint()` validates `self.teach` (if `Some`) and includes `"teach": self.teach` in the hashed canonical JSON so a replay with a different teach mark conflicts (`Closed`), while an identical replay returns `DecisionDisposition::Replayed` with 0 extra signals.
2. **Shared step & label extractor + validation against pinned bundle (F5 fix):**
   - Add a single pure helper `model_step_teach_options(bundle: &PublishedBundle) -> Vec<DecisionModelStepOption>` in `src/application/workflow/decisions.rs` (reused by BOTH `decisions/read.rs` and `decisions.rs:submit_on_typed`):
     - Walks the compiled workflow definition's steps (`bundle.compiled().graph().definition().steps`) in deterministic order, keeping steps where `ModelStep::of(step.step_type.as_str())` is `Some(kind)`.
     - For `ModelStep::Classify`: extracts declared labels covering **both** shapes supported by `finite_labels` (`src/application/workflow/registry/families.rs:368-395`): top-level `output_schema.enum` AND `output_schema.properties.label.enum` (using `bundle.compiled().step_output_schema(&step_id)`).
     - For `ModelStep::Decide`: extracts declared choices from the step's `Routes::Choices` (sorted choice names in the compiled definition).
     - For `ModelStep::AgentRun`: `labels = vec![]`.
   - In `decisions.rs:submit_on_typed`:
     - **Before** branching into `token_allowance`, `action_approval`, or `business` (`decisions.rs:1116-1125`), if `let Some(teach) = &command.teach`:
       - Load the pinned bundle via `admission_binding::read_saved_binding(tx, scope.company, WorkflowBindingId::new(run.binding_id), scope.run.as_uuid()).await?` (exact same helper as `decisions.rs:1152` and `decisions/read.rs:212`).
       - Validate `teach` against `model_step_teach_options(binding.bundle())`:
         - If `teach.scope == TeachScope::Step`: `step_key` must match one of the returned model steps; if `expected_label` is `Some(label)`, the matched step must be `Classify` or `Decide` and `label` must be in its `labels` list (else `AppError::BadRequest`).
       - Require at least one of non-empty trimmed `teach.note`, non-empty trimmed `command.feedback`, or `teach.expected_label.is_some()` (else `AppError::BadRequest`).
     - Burn exposed link codes on `command.feedback` AND `teach.note` (if present) across ALL THREE branches (including `action_approval` / desk reply approvals and `token_allowance`).
3. **Access level & transactional capture on first application across ALL THREE branches (F5 fix):**
   - Compute `decision_displayed_level`: `workflow_decisions` has no access-level column; compute `max(run.content_level, max(visible related history run content_level))` using the exact same related-history visibility logic as `decisions/read/history.rs` + `view_visibility::run_levels_on` (for the submitting reviewer's clearance, so the recorded signal level is at least the run's `content_level` and at least the highest visible history run level shown on the decision page).
   - Capture the signal inside `submit_on_typed` right after the branch commits its first application (`DecisionDisposition::Applied`) — covering `business`, `action_approval` (including desk reply approvals with `reply_proposal_id`), and `token_allowance`, and NEVER on `DecisionDisposition::Replayed`:
     - If `let Some(teach) = &command.teach`: write `kind = 'teach'`, `decision_id = Some(command.decision.0)`, `scope_hint = Some(teach.scope)`, `workflow_id = (if Step) Some(run_workflow_id)`, `step_key = teach.step_key`, `expected_label = teach.expected_label`, `text` combining trimmed `teach.note` and `command.feedback` (or `Corrected label: <expected_label>` when both are empty, bounded to `<= 4096` UTF-8 bytes), `author = reviewer's CreationProvenance`, `access_level = decision_level`.
     - Else if `!command.feedback.trim().is_empty()`: write `kind = 'decision_feedback'`, `decision_id = Some(command.decision.0)`, `scope_hint = None`, `text = trimmed_feedback` (bounded to `<= 4096` UTF-8 bytes), `author = reviewer's CreationProvenance`, `access_level = decision_level`.
4. **Decision page "Teach this desk" fieldset (`DecisionView` + `pages/workflow_decision/forms.rs` + `routes/workflows/decisions.rs` — F5 fix):**
   - Extend `DecisionView` with `pub teach_options: Option<DecisionTeachOptions>` (populated in `decisions/read.rs` ONLY when the run is on a desk whose `learning_mode_effective != 'off'`; `None` when mode is `off`, room, or deskless):
     - `model_steps: Vec<DecisionModelStepOption>` (from the shared `model_step_teach_options(binding.bundle())`).
   - In `forms.rs:submission`: when `view.teach_options.is_some()`, render `<fieldset class="space-y-2">` AFTER the Feedback textarea and BEFORE the submit buttons (preserving existing `workflow-decisions.mjs` Tab order, and adhering to `pages/AGENTS.md`: no `*-bordered`, no per-field border/radius utilities, only classes present in `assets/app.css`):
     - `<legend class="font-semibold">Teach this desk</legend>`
     - Checkbox `<input id="teach-enabled-..." type="checkbox" name="teach_enabled" value="1" class="checkbox checkbox-sm">` with `<label for="...">Turn this feedback into a teaching signal</label>`
     - Scope `<select id="teach-scope-..." name="teach_scope" class="select w-full">` (`desk` = "This desk", `department` = "Its department", `step` = "One step")
     - Step `<select id="teach-step-..." name="teach_step_key" class="select w-full">` listing `model_steps` (with `""` = "(none)")
     - Label `<select id="teach-label-..." name="teach_expected_label" class="select w-full">` grouped by `<optgroup label="<step_key>">` for every `Classify`/`Decide` step with non-empty `labels`, using unambiguous option values `<step_key>::<label>` (so non-JS form submission works without cross-step label ambiguity, and `routes/workflows/decisions.rs` splits/validates the selected `<step_key>::<label>` against `teach_step_key` cleanly!)
     - Note `<textarea id="teach-note-..." name="teach_note" rows="2" maxlength="1024" class="textarea w-full">` with `<label for="...">Teaching note (optional)</label>`
   - `routes/workflows/decisions.rs`:
     - `SubmitBody` (JSON API) accepts `#[serde(default)] pub teach: Option<TeachMark>`.
     - UI form handler parses `teach_enabled`, `teach_scope`, `teach_step_key`, `teach_expected_label` (accepting either `<step_key>::<label>` matching `teach_step_key` or plain `<label>`), `teach_note` into `Option<TeachMark>`, preserving inputs on validation error.
   - Update `scripts/tests/workflow-decisions.mjs` + Rust browser fixture producer with a teach-fieldset check (Playwright CLI explicitly marked `NOT EXERCISED` locally if `node_modules` is absent; full HTML + form submission verified in Rust tests).

### D4. Agent suggestions: `propose_learning` (Batch C — F6 fix)

1. **Tool definition (`src/domain/entities/agent_capability.rs` + `src/application/workflow/learning_tools.rs`):**
   - `AgentBuiltinTool::ProposeLearning` (`name() = "propose_learning"`, `parse("propose_learning")`, `effect = ActionEffect::Write`, `ToolKind::Learning`, `AgentToolTarget::ProposeLearning`, `ToolAccounting::Receipt`).
   - Exact description: `"Suggest a lasting practice when a company member corrects you or says how work should be done from now on. A person or the company's policy decides; this never changes your current instructions."`
   - Input schema (`additionalProperties: false`):
     - `text`: string, 1–512 bytes (trimmed)
     - `scope`: enum `["desk", "department", "step"]`
     - `reason`: string, 1–500 chars (trimmed)
   - Output schema (`additionalProperties: false`):
     - Success: `{"status": "queued", "signal": "<uuid>"}`
     - Error (refusal): `{"error": {"code": "<string>", "message": "<string>"}}`
   - Trusted snapshot check `is_trusted_propose_learning_snapshot(snapshot)` enforced by `authority.rs:supported_publication`.
   - Verified `migrations/20260817000000_init_schema.sql:15290-15456`: neither `agent_history_preparation_valid` nor `agent_history_checkpoint_matches` constrains `tools[*].target.kind`, and no top-level `PreparedAgent` field is added — **`PREPARED_AGENT_VERSION` stays `10`**.
2. **Offering & freezing (`agent_history/frozen.rs` + `agent.rs` — F6 fix):**
   - Grantable per agent in `agent_authoring/catalog.rs:builtins` (always listed in the authoring picker like `channel.call` and `goal.status`; `builtin_agent_library.rs` currently defines only `agent-builder`, which answers its direct address rather than a shared desk).
   - **Keep `ProposeLearning` in `candidate.prepared` whenever granted** (do NOT strip in `candidate_on`!).
   - In `frozen::restore_on`: inspect `saved["tools"]` — if `saved["tools"]` does NOT contain an entry with `target.kind == "propose_learning"`, call `prepared = prepared.without_propose_learning()?` before `with_frozen_history(history)?`. This guarantees exact `serde_json::to_value(&prepared) == saved` equality under **both** mid-run `on -> off` AND `off -> on` desk-mode flips!
   - In `frozen::freeze_on` (fresh freeze, after `restore_on` returns `None`): check whether the run's `channel_id` is a desk with `learning_mode_effective != 'off'`; if NOT (mode is `off`, room, or deskless), call `prepared = prepared.without_propose_learning()?` before `selection::select_on` and freezing `document`.
3. **Runtime execution, limits, dedup, and checkpoint replay (`src/adapters/persistence/workflow/learning_tool_checkpoint.rs` + `src/adapters/workflow_agent/mod.rs` + `src/infra/workflow.rs`):**
   - Trait `ProposeLearningDispatch` in `application/workflow/learning_tools.rs` wired into `AgentActionTools` (`adapters/workflow_agent/mod.rs`) and `infra/workflow.rs` (matching `GoalStatusDispatch` + `MemoryToolRuntime`).
   - Inside `PostgresPersistence::propose_learning(fence, call)` under `WriteBound`:
     1. Acquire `companies FOR SHARE` first (matching `submit_on_typed` lock order — F3 fix), then lock `workflow_runs FOR UPDATE`, verify live fence (`lease::lock_fence`) and exact `origin` matching the frozen `ProposeLearning` snapshot, and load `task_harness_runs` invocation checkpoint (matching `memory_tool_checkpoint.rs:load_call_on`).
     2. **Replay check:** if this `invocation_id` already committed a result in the harness checkpoint, return the exact stored result WITHOUT writing a second signal or consuming a slot!
     3. Validate input (`text` 1–512B, `scope` in `desk|department|step`, `reason` 1–500 chars); on invalid input, commit `{"error": {"code": "learning.invalid_input", "message": "..."}}` into checkpoint and return.
     4. Check `run.channel_id` is a desk and `learning_mode_effective(company, channel_id) != 'off'`; if off / not a desk, commit `{"error": {"code": "learning.not_enabled", "message": "..."}}` into checkpoint and return.
     5. **Dedup within run:** check `SELECT id FROM learning_signals WHERE company_id = $1 AND run_id = $2 AND kind = 'suggestion' AND text = $3 LIMIT 1`. If found, commit `{"status": "queued", "signal": existing_id}` into checkpoint and return (does NOT consume another of the 3 slots).
     6. **Limit 3 per run:** count `kind = 'suggestion'` signals for `(company_id, run_id)`. If `>= 3`, commit `{"error": {"code": "learning.suggestion_limit", "message": "..."}}` into checkpoint and return.
     7. Call `capture_signal_on` with `kind = 'suggestion'`, `scope_hint = Some(call.scope)`, `workflow_id = (if Step) Some(run.workflow_id)`, `step_key = (if Step) Some(execution.step_id)`, `text = trimmed_text`, `reason = Some(trimmed_reason)`, `author = CreationProvenance::agent(agent_id, agent_name)`, `external` (via D2), `access_level = run.content_level`.
        - If `CaptureOutcome::Inserted(id)`: commit `{"status": "queued", "signal": id}` into checkpoint.
        - If `CaptureOutcome::DroppedCap`: commit `{"error": {"code": "learning.queue_full", "message": "..."}}` into checkpoint (note: because no `learning_signals` row was inserted, `learning.queue_full` does NOT consume one of the 3/run suggestion slots).

### D5. Run failures (Batch D — F4 fix)

1. **Both failure insertion points covered (F4 fix):**
   - **Path 1 (`escalations::run_failed_on`):** Call `learning_signals::capture_run_failure_on(db, scope, reason).await?;` AFTER the internal escalation-handling / notification-origin suppression checks (`escalations.rs:106-114`, so internal escalation/notification-origin runs are excluded) and BEFORE the `chosen.policy IS NOT NULL` escalation-case check (so root desk runs fail-capture even when no escalation policy is configured!).
   - **Path 2 (`recovery::route_failure`, `recovery.rs:324-345`):** When a step fails via an authored `final_error -> $end` route (`target == TransitionTarget::End`), `batch_commit::complete` transitions `workflow_runs.state = 'failed'` and `route_failure` returns `Ok(true)`, bypassing `escalations::run_failed_on`. Invoke `learning_signals::capture_run_failure_on(db, scope, failure.code()).await?;` right after `batch_commit::complete` succeeds when `target == TransitionTarget::End` and `workflow_runs.state = 'failed'`!
2. **Behavior & level-safe last tool error extraction (F4 fix):**
   - Only fires when `run.state = 'failed'` AND `run.parent_run_id IS NULL` (root runs only; child runs write 0 signals), and `run.channel_id` is a desk with `learning_mode_effective != 'off'`.
   - Loads `step_key` (`workflow_executions.step_id`), `workflow_id`, `content_level`, `content_exact` from `workflow_runs`.
   - **Last tool error extraction & level guard (`02` D.1):**
     - Query the latest `task_harness_runs` row for `(company_id, run_id, execution_id)` (if any).
     - Fallibly decode `RunCheckpoint` and `workflow_prepared` (`PreparedAgent`).
     - Find the last invocation in `checkpoint.invocations` whose committed `result` contains an `"error"` object/message.
     - Look up that invocation's prepared tool target in `PreparedAgent::tools` and check `exactness::tool_result_exact(target)` AND `run.content_exact == true`.
     - Include a bounded summary of the tool error ONLY when `run.content_exact && tool_result_exact(target)` (proving the error came from a level-accounted tool at or below `run.content_level == signal.access_level`; unaccounted HTTP/MCP errors or inexact runs omit the tool error detail and record only `step_key` + `failure_code`, never leaking higher-level or unaccounted error text!).
   - Author provenance: `CreationProvenance::system()`.
   - Backed by `ON CONFLICT (company_id, run_id) WHERE kind = 'run_failure' DO NOTHING` + `workflow_runs FOR UPDATE`, guaranteeing competing settlement and cancellation write at most 1 signal between them (1 if failure won first, 0 if cancel won first).

---

## Inventories behind universal claims (`references/author-decisions.md`)

| Claim | Search (command, scope) | Hits | Disposition per hit |
| --- | --- | --- | --- |
| Every decision submission path (including reply approvals & chat cards) goes through `submit_on_typed` | `trail grep "UPDATE workflow_decisions" --in src/adapters/persistence/` + `trail grep "submit_on_typed"` + `trail grep "approval_decision_id"` | 2 production SQL writes: `decisions.rs:submit_business_on` & `decision_approvals.rs:record_choice`, both called exclusively from `decisions.rs:submit_on_typed` (reached by `decisions.rs:submit_decision` and `interactive.rs:settle_callback`) | Validate `teach`, burn link codes on `feedback` + `teach.note`, and capture signals on `Applied` across all three branches (`business`, `action_approval`, `token_allowance`) in `submit_on_typed` |
| Every run-failure transition reaches `capture_run_failure_on` | `trail grep "state='failed'" --in src/adapters/persistence/workflow/` + `trail grep "run_failed_on"` + `trail callers "settle_run"` + `recovery.rs:route_failure` | 14 unhandled failure sites -> `escalations::run_failed_on` + authored `final_error -> $end` in `recovery::route_failure` (`batch_commit::complete`) | Call `capture_run_failure_on` in BOTH `escalations::run_failed_on` (after internal escalation/notification-origin suppression) AND `recovery::route_failure` when `final_error -> $end` fails the run; DB unique partial index `learning_signals_one_failure_per_run_idx` guarantees at most 1 signal |
| Every `AgentBuiltinTool` & `ToolKind` & `AgentToolTarget` exhaustiveness site is updated for `ProposeLearning` | `trail grep "GoalStatus" --in src/` + `trail grep "SearchMemory" --in src/` | 16 production files (`agent_capability.rs`, `learning_tools.rs`, `publication/types.rs`, `agent.rs`, `agent_context.rs`, `agent_contract.rs`, `exactness.rs`, `exactness_tests.rs`, `sample/tools.rs`, `agent_authoring/catalog.rs`, `agent_publication/tools.rs`, `workflow/authority.rs`, `workflow/resources.rs`, `workflow_authoring/preview.rs`, `adapters/workflow_agent/mod.rs`, `infra/workflow.rs`) | Wire `ProposeLearning` cleanly across all sites; `init_schema.sql:15290-15456` verified unconstrained on `tools[*].target.kind` (`PREPARED_AGENT_VERSION` remains `10`) |
| Every place using the outsider predicate shares one helper without altering `channel_call` | `trail ask "answers_external_on"` + `channel_call_authoring_tests.rs:81` | 1 existing site: `channel_call_target.rs:716` | Extract message-audience SQL unchanged to `external_audience::answers_external_on`; `learning_signals` computes `(access_mode == "public") || answers_external_on(...)` |
| Every storage retention path respects `learning_signals` FKs & 90-day sweep | `storage.rs` + `storage_retention.rs` + `storage_retention_eligible.sql` | `retire_tree` + `storage::sweep` | `pass_run_id` `ON DELETE SET NULL`, `decision_id` `ON DELETE CASCADE`, `storage_retention_eligible.sql` protects `state = 'claimed'`, `sweep_learning_signals` deletes `handled`/`dropped` older than 90 days |

## Risk prompts (`references/author-decisions.md`)

- **Production reach:** `capture_signal_on` called inside production `submit_on_typed` (all 3 branches), `propose_learning` (wired in `infra/workflow.rs` -> `AgentActionTools`), `escalations::run_failed_on`, and `recovery::route_failure` (`final_error -> $end`); `sweep_learning_signals` wired into `WorkflowStorageMaintenance::sweep`; Decision page renders teach fieldset from live `DecisionView.teach_options`.
- **Trust:** `propose_learning` verifies trusted snapshot, run fence, and live desk mode (`learning.not_enabled`); `TeachMark` validates step key against the run's pinned workflow bundle (`admission_binding::read_saved_binding`) and label against the step's declared labels (`finite_labels` both shapes + `Routes::Choices`); `run_failure` includes last tool error ONLY when `run.content_exact && exactness::tool_result_exact(target)`.
- **Provider contract:** Zero model calls in any capture path (`02` Acceptance #2).
- **State:** `learning_signals.state`: `pending` (`pass_run_id IS NULL, handled_at IS NULL`) -> `claimed` (`pass_run_id IS NOT NULL, handled_at IS NULL`) -> `handled` / `dropped` (`handled_at IS NOT NULL`). Decision replay returns `Replayed` with 0 extra signals; `propose_learning` replay returns the committed invocation result with 0 extra signals.
- **Bounds:** `text` 1–4096B (`suggestion` text 1–512B, reason 1–500 chars), `TeachMark.note` <= 1024B, `expected_label` 1–140B, `step_key` 1–128B, pending cap 500/department (with visible `departments.learning_signals_dropped`), `propose_learning` max 3/run (`learning.queue_full` does not consume a slot), 90-day retention sweep for `handled`/`dropped`.
- **Concurrency:** `submit_on_typed` and `propose_learning` hold `companies FOR SHARE` (conflicting with `companies FOR NO KEY UPDATE` in `department/archive.rs` and `learning/writes.rs`); `guard_failure::fail_on` holds `companies FOR NO KEY UPDATE`; worker failure paths use `DEFERRABLE INITIALLY DEFERRED` FK on `department_id` matching `workflow_escalation_cases`; `capture_signal_on` never locks `departments FOR UPDATE` and serializes pending-cap accounting via 64-bit `pg_advisory_xact_lock(hashtextextended('learning_signals:' || $1::text || ':' || $2::text, 0))`. Competing settlement vs cancellation serializes on `workflow_runs FOR UPDATE` + `learning_signals_one_failure_per_run_idx`.
- **Secrets:** Burn link codes in `TeachMark.note` alongside `command.feedback` across all 3 decision branches; never include unaccounted or inexact tool errors in `run_failure` signals.
- **Copy:** Department Learning section displays dropped-signal count when `> 0`; Decision page "Teach this desk" fieldset appears only when desk learning is on, using daisyUI 5 classes present in `assets/app.css` (no `*-bordered`, no per-field border/radius utilities).

## Acceptance mapping (`references/verification-contracts.md`)

| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| AC1: Decision feedback & teach capture on first application only, never on replay (`02` B1–B3) | `submit_decision` on business decision AND rejected `action_approval`: feedback only, valid `TeachMark`, identical replay, replay with changed `TeachMark`, link-code burn in `TeachMark.note`, plus coexistence of decision signal + failure signal on rejected approval | First app writes 1 `decision_feedback` or `teach` signal; identical replay writes 0 extra signals (`Replayed`); changed `TeachMark` with same key returns `Conflict`; exposed link code in `TeachMark.note` burned; rejected approval writes decision signal and separate `run_failure` signal | `learning_capture_decision_feedback_teach_and_replay` (`logs/FBL-P02-B1-learning-capture.txt`) | PASS |
| AC2: Invalid `TeachMark` step/label refused (`02` B1) | `submit_decision` with non-model step, nonexistent step, `expected_label` on `agent.run`, or undeclared label on both `ai.classify` schema shapes and `decision.agent` | Refused with `BadRequest`; decision remains open and 0 signals written; valid labels on both `ai.classify` shapes and `decision.agent` succeed | `learning_capture_teach_validation_refusals` (`logs/FBL-P02-B1-learning-capture.txt`) | PASS |
| AC3: Mode `off`, room, and deskless runs write no signal (`02` A4) | Decision submission on desk with mode `off`, on a room (even with dept mode `review`), and on a deskless run | 0 signals written across all 3 cases; `teach_options == None` | `learning_capture_off_room_and_deskless_write_none` (`logs/FBL-P02-B1-learning-capture.txt`) | PASS |
| AC4: Shared outsider predicate (`02` A2) | `external_audience::answers_external_on` + signal capture on public desk, members-only desk with outside mail, and internal-only thread | `external == true` on public desk and outside-mail thread; `external == false` on internal-only thread; `channel_call_authoring_discovery_lists_callable_public_desks` still passes | `learning_capture_outsider_predicate_and_access_level` (`logs/FBL-P02-B1-learning-capture.txt`) + `channel_call` suite (`logs/FBL-P02-B1-regressions.txt`) | PASS |
| AC5: Access level recorded (`02` A3) | Signals from level-5 run and level-1 child decision whose visible parent history run is level-5 | `learning_signals.access_level` equals `max(run.content_level, decision_displayed_level)` (`5` in both cases) | `learning_capture_outsider_predicate_and_access_level` (`logs/FBL-P02-B1-learning-capture.txt`) | PASS |
| AC6: Pending cap 500 drops excess & increments counter + 90-day retention & `retire_tree` (`02` A5–A6) | Insert 500 pending signals on a department, trigger 501st capture; age `handled`/`dropped` signals past 90 days and run `sweep_learning_signals`; verify `retire_tree` skips `claimed` pass runs and sets `pass_run_id = NULL` on `handled` | 501st skipped, `departments.learning_signals_dropped == 1` and shown on department Learning page; >90d `handled`/`dropped` deleted while `pending` and <90d retained; `retire_tree` skips `claimed` and retires `handled` setting `pass_run_id = NULL` | `learning_capture_pending_cap_dropped_counter_and_retention` (`logs/FBL-P02-B1-learning-capture.txt`) | PASS |
| AC7: `propose_learning` offering, both mid-run mode flips (`on->off` & `off->on`), 3/run cap, dedup, `queue_full` & live replay (`02` C1–C4) | Real `AgentPreparation` + `WorkflowAgentRuntime` + `ProposeLearningDispatch` on desk with mode `review`, mode `off`, mid-run `off -> review` and `review -> off` flips, 5 suggestions (including duplicate normalized text), live checkpoint replay, and full 500-signal queue | Offered only when on with exact description; both mid-run flip directions preserve frozen equality; `review -> off` returns `learning.not_enabled`; duplicate text returns original signal without consuming slot; 4th distinct returns `learning.suggestion_limit`; live checkpoint replay returns exact receipt with 0 duplicate rows; `learning.queue_full` does not consume a 3/run slot; author is agent | `learning_capture_propose_learning_lifecycle_and_replay` (`logs/FBL-P02-B1-learning-capture.txt`) | PASS |
| AC8: Root run failure (unhandled AND `final_error -> $end`) writes 1 signal, child writes 0, tool error level-gated (`02` D1) | Failed root run (unhandled failure AND authored `routes.error -> $end`) vs failed child run; failed run with exact accounted tool error vs unaccounted HTTP tool error | Root writes 1 `run_failure` signal with `step_key` + `failure_code` + accounted tool error (omitting unaccounted HTTP tool error); child writes 0; authored `error -> $end` writes 1 | `learning_capture_run_failure_root_vs_child_and_error_level` (`logs/FBL-P02-B1-learning-capture.txt`) | PASS |
| AC9: Competing settlement and cancellation write at most 1 signal (`02` Focused checks) | Two concurrent tasks racing terminal failure settlement (`release_io`) vs `cancel` on same active root run on learning-on desk | Total `run_failure` signals for the run is `<= 1` (1 if settlement won, 0 if cancel won); zero deadlocks | `learning_capture_competing_settlement_and_cancel` (`logs/FBL-P02-B1-learning-capture.txt`) | PASS |
| AC10: Decision page "Teach this desk" fieldset (`02` B4) | HTML render of decision page on learning-on vs learning-off desk + form parser unit test + `workflow-decisions.mjs` fixture update + static CSS audit | Fieldset rendered only when desk mode != `off`, sits after Feedback and before submit buttons, groups labels with `<optgroup>` + `<step_key>::<label>`, parses/validates cleanly, 0 missing Tailwind classes (Playwright & Tailwind CLIs `NOT EXERCISED` locally per `FBL-N002`) | `learning_capture_decision_page_teach_fieldset` + `learning_capture_parse_teach_form_handles_grouped_labels_and_rejects_mismatch` (`logs/FBL-P02-B1-learning-capture.txt`), `logs/FBL-P02-B1-css.txt`, `decision_browser_markup_and_closed_draft_recovery` (`logs/FBL-P02-B1-regressions.txt`) | PASS (browser/CSS CLIs NOT EXERCISED) |
| AC11: Regression & repository gates (`02` Focused checks, `AGENTS.md`) | `learning_`, `workflow_decision`, `channel_call`, `memory_scope`, `exactness`, `workflow_storage_`, `sqlx migrate run`, `cargo sqlx prepare --check -- --all-targets`, `source_modules`, `check-integration-docs.py`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` | All pass cleanly with 0 failures and 0 warnings | `logs/FBL-P02-B1-R1.evidence.json` (9 PASS, 0 FAIL, 1 NOT EXERCISED) | PASS |

## Check results

Frozen snapshot `FBL-P02-B1-R1`:
- **Base commit:** `2a208483183cabf58229d4edfda9fd271556113f`
- **Snapshot digest:** `f9e61722a8840c1802d2867285cf215b0b23de50492e3aa7f80f2241a45659c1`
- **Pinned coordination:** `logs/FBL-P02-B1-R1-coord-r2.md` (`Revision: 2`)
- **Evidence manifest:** `logs/FBL-P02-B1-R1.evidence.json` (validated by both `implement-neon-reviewed-2-4/scripts/check-evidence.py` and `scripts/check-workflow-evidence.py`: `{"FAIL": 0, "NOT EXERCISED": 1, "PASS": 9}`)
- **Implementation notes addressing gate watch-outs & schema discovery:**
  - Watch-out #1 (`learning_tool_checkpoint.rs`): uses `checkpoints::authorize_on` + `checkpoints::lock_owner` directly (`companies FOR NO KEY UPDATE` -> `workflow_runs FOR UPDATE`) without acquiring a redundant `companies FOR SHARE`.
  - Watch-out #2 (`storage_retention_eligible.sql`): uses `tree(run_id)` CTE (`JOIN tree ON tree.run_id=signal.pass_run_id`).
  - Schema discoveries caught by tests: added dedicated `LearningSignalAuthor` + `public.valid_learning_signal_author(author jsonb)` supporting `user` | `agent` | `system` (with per-kind actor_type enforcement) rather than altering `valid_creation_provenance` globally; added `'propose_learning'` to `agent_tool_bindings` builtin & reserved alias CHECK constraints (`init_schema.sql:12775,12787`).
