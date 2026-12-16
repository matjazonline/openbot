# Phase `p05` Review Log

## Gate `FBL-P05-B1-G1` — Architecture Gate

- **Status:** `PASS` (Round 2)
- **Coordination baseline:** `plan/feedback-learning/phases/p05/docs/logs/FBL-P05-B1-G1-coord-r5.md` (rev 5, verified identical to `plan/feedback-learning/COORDINATION.md`)
- **Design spec:** `plan/feedback-learning/phases/p05/docs/TASK.md` (Rev 2)
- **Reviewer:** Fresh Phase `p05` Reviewer (B) (Gemini 4 Neon High fallback; `agy usage --json` showed `3p-weekly = 0%`)

## Rounds

| Round | Gate | Coord Rev | Verdict | Summary |
| --- | --- | --- | --- | --- |
| R1 | `FBL-P05-B1-G1` | rev 5 (verified fresh) | `FAIL` | 7 blocking architectural/security/schema defects (`FBL-P05-G1-F1`..`F7`) and 4 non-blocking notes (`FBL-P05-G1-N1`..`N4`) identified against live codebase before implementation. |
| R2 | `FBL-P05-B1-G1` | rev 5 (verified fresh) | `PASS` | `TASK.md` Rev 2 cleanly resolves all 7 blocking findings (`FBL-P05-G1-F1`..`F7`) and incorporates `N1`..`N4`; added 3 non-blocking implementation reminders (`N5`..`N7`) to verify at code review. |

## Notes

- **`FBL-P05-G1-N1` (`StepSkillsView.mode` derivation):** Incorporated in `TASK.md` §2.2.
- **`FBL-P05-G1-N2` (`gather` `fold_skills` unit reachability & ownership):** Incorporated in `TASK.md` §3.1.
- **`FBL-P05-G1-N3` (CSRF `UI_WRITE_ROUTES` & `learning_review_approvable`):** Incorporated in `TASK.md` §3.3 & §3.4.
- **`FBL-P05-G1-N4` (Catalogue/template synchronization):** Incorporated in `TASK.md` §3.2.
- **`FBL-P05-G1-N5` (`ModelOnly` `proof_on` empty-candidate check):** Compare `run_practices` set equality unconditionally in `proof_on` (even when `candidate.prepared` has 0 practices and 0 skills) so a stale non-empty `run_practices` from an earlier commit is caught if all practices/skills were retired before `proof_on` ran.
- **`FBL-P05-G1-N6` (Recent-use association check for admins):** Do not short-circuit channel/principal run visibility with `is_owner() || is_admin()` in `TASK.md` §2.3 — always enforce the association predicate (`authorize_channel` / `direct_thread_can_view`, falling back to company admin/owner only when `channel_id IS NULL AND principal_id IS NULL`), matching `src/adapters/http/routes/workflows/ui/runs/mod.rs:L253-L256` and `src/adapters/persistence/workflow/association.rs:L52-L90`.
- **`FBL-P05-G1-N7` (`ai.classify` nested `properties.label.enum`):** Ensure `extract_model_step_labels` checks both top-level `enum` and `properties.label.enum` for `ModelStep::Classify`, matching `src/application/workflow/decisions.rs:L196-L201` and `src/adapters/persistence/workflow/learning_steps/mod.rs:L322-L325`.

## Findings

### Resolution Status (Round 2)

| ID | Status | Verified in `TASK.md` Rev 2 |
| --- | --- | --- |
| `FBL-P05-G1-F1` | Resolved | §1.3 (lines 38–46) |
| `FBL-P05-G1-F2` | Resolved | §2.1 (lines 60–68) |
| `FBL-P05-G1-F3` | Resolved | §3.3 (lines 142–162) |
| `FBL-P05-G1-F4` | Resolved | §2.3 (lines 75–89) & §3.4 (lines 170–174) |
| `FBL-P05-G1-F5` | Resolved | §1.4 (lines 48–50) & §4.2 (lines 192–194) |
| `FBL-P05-G1-F6` | Resolved | §4.1–§4.3 (lines 180–215) |
| `FBL-P05-G1-F7` | Resolved | §3.1–§3.2 (lines 95–140) |

### Round 1 Blocking Findings (Historical Record)

#### `FBL-P05-G1-F1` — Schema FK `ON DELETE SET NULL` crashes `learnings.company_id NOT NULL`, and learning triggers block both `folded_into` and cross-step superseding
- **Evidence:**
  - `TASK.md` §1.3 (lines 40–42) & §4.2 (line 179)
  - `migrations/20260817000000_init_schema.sql:L23983` (`learnings.company_id uuid NOT NULL`)
  - `migrations/20260817000000_init_schema.sql:L12806-L12807` (`ON DELETE SET NULL (live_skill_id)` precedent)
  - `migrations/20260817000000_init_schema.sql:L24073-L24087` (`public.guard_learning_insert()`)
  - `migrations/20260817000000_init_schema.sql:L24095-L24111` (`public.guard_learning_immutability()`)
  - `migrations/20260817000000_init_schema.sql:L24417-L24423` (`public.guard_skill_revision_immutable()`)
- **Defect:**
  1. `CONSTRAINT learnings_folded_into_fk FOREIGN KEY (company_id, folded_into) REFERENCES public.skill_revisions(company_id, id) ON DELETE SET NULL` omits the column list. In PostgreSQL, `ON DELETE SET NULL` on a composite FK nulls **every** referencing column (`company_id` AND `folded_into`), which fails the `NOT NULL` constraint on `learnings.company_id` whenever a folded-into skill is deleted.
  2. `TASK.md` §1.3 refers to a non-existent `guard_learning_update()`; the live trigger function is `public.guard_learning_immutability()` (`L24095`). It currently excludes only `['state', 'retired_at', 'retired_by', 'retired_reason']` (`L24100-L24102`), so setting `folded_into` during fold retirement will raise `23514`, AND `IF OLD.state <> 'active'` (`L24097`) will block the FK `ON DELETE SET NULL (folded_into)` cascade.
  3. `public.guard_learning_insert()` (`L24082`) rejects `replaced.step_key IS DISTINCT FROM NEW.step_key`, which blocks every `Move { to_step }` superseding insert (`replaces_id = old.id`, `from_step != to_step`) during publish and manual orphan moves.
- **Required fix:**
  1. Use PostgreSQL column-scoped `ON DELETE SET NULL (folded_into)` on `learnings_folded_into_fk` (matching `agent_skill_assignments` at `L12806-L12807`).
  2. Update `public.guard_learning_immutability()`:
     - When `OLD.state = 'active'`: include `'folded_into'` in the diff exclusion array and enforce `(NEW.retired_reason = 'folded') = (NEW.folded_into IS NOT NULL)`.
     - When `OLD.state = 'retired'`: permit the update ONLY when `OLD.retired_reason = 'folded' AND OLD.folded_into IS NOT NULL AND NEW.folded_into IS NULL`, `(to_jsonb(NEW) - ARRAY['folded_into']::text[]) IS NOT DISTINCT FROM (to_jsonb(OLD) - ARRAY['folded_into']::text[])`, AND `NOT EXISTS (SELECT 1 FROM public.skill_revisions WHERE company_id = OLD.company_id AND id = OLD.folded_into)` (mirroring `guard_skill_revision_immutable()` at `L24419` so direct `UPDATE`s cannot clear `folded_into`).
  3. Update `public.guard_learning_insert()` to allow `replaced.step_key IS DISTINCT FROM NEW.step_key` ONLY when `NEW.scope = 'step' AND replaced.scope = 'step' AND replaced.workflow_id = NEW.workflow_id AND replaced.kind = NEW.kind`.

#### `FBL-P05-G1-F2` — `ModelOnly` ambiguity resolution (`proof_on`) can omit or diverge from `run_practices`
- **Evidence:**
  - `TASK.md` §2.1 (lines 55–57)
  - `src/adapters/persistence/workflow/agent_history/preparation.rs:L54-L62, L118-L151, L201-L230`
- **Defect:**
  - When `prepare_on` for a `ModelOnly` step (`ai.classify`, `decision.agent`) hits `Attempt::Ambiguous`, `resolve_on` executes `proof_on` in a read-only rolled-back transaction.
  - Before the harness creates its `task_harness_runs` row, `restore_model_only_on` returns `None`. When `max_access_level()` is `None` or `AccessLevel::PUBLIC`, `proof_on` (`L215-L229`) skips `content_level_at_least_on` and unconditionally returns `Evidence::Applied(Preparation::Ready(candidate.prepared))`:
    - If `prepare_on` actually rolled back, the step runs with **zero** `run_practices` rows.
    - If `prepare_on` committed set S1 and a learning or skill changed before `proof_on` ran, `proof_on` returns fresh S2 while `run_practices` still holds S1, breaking the Batch A invariant that `run_practices` matches the prepared document.
- **Required fix:**
  - In `proof_on` when `candidate.context.is_none()` and `restore_model_only_on` returns `None`, verify that the `(learning_id, skill_revision_id, layer)` rows in `run_practices` for `(company_id, run_id, execution_id)` match `candidate.prepared` whenever `candidate.prepared` has non-empty practices or skills; return `Evidence::NotApplied` on mismatch so `WriteBound` safely retries `prepare_on` (which deletes and rewrites `run_practices`).

#### `FBL-P05-G1-F3` — Cross-unit skill overwrite & missing lock/ceiling checks in `apply_fold_on` and `learning.apply`
- **Evidence:**
  - `TASK.md` §3.3 (lines 112–139)
  - `src/adapters/persistence/workflow/learning_steps/apply.rs:L114-L126, L332-L342, L369-L379`
  - `src/adapters/persistence/skill.rs:L387, L906-L927, L1038-L1053`
- **Defect:**
  1. **Cross-unit privilege escalation:** `apply_fold_on` for `target = existing` verifies `(scope, skill_id)` is in `layer_skills` but omits `require_unit_management_on(tx, actor, company, skill.unit_id)`. Because a child department can attach a parent/root skill via `unit_reaches`, a child-department manager (or reviewed pass submitter) could fold child-unit learnings into a parent/root company-wide skill and overwrite a skill they do not manage. Similarly, `target = new` must verify `require_unit_management_on` for the resolved `owning_unit_id`, and `learning.apply` must check `user_manages_scope_on` for folds (matching `changes` at `L369-L379`).
  2. **Missing workflow locks for fold-only passes:** `apply.rs:L114` only collects workflows from `changes`. Step-scoped folds must also be passed into `collect_referenced_workflows(&changes, &folds)` before `acquire_scope_locks_on` so `workflow_definitions` and active bindings are locked in global lock order and `validate_scope_ownership` works when `changes` is empty.
  3. **Missing read-ceiling & `raised_level` tracking in `apply_auto`:** Unreviewed `apply_auto` must verify every absorbed learning's `access_level <= read_ceiling` (refusing `learning.level_above_ceiling` otherwise) and update `raised_level = raised_level.max(absorbed.access_level)` so `workflow_runs.content_level` and `learning_step_receipts` stay monotone (matching `apply.rs:L332-L342`).
  4. **Lock ordering against `delete_company`:** `skill.rs::delete_company` (`L914`) deletes `skills` without `companies FOR NO KEY UPDATE`, acquiring locks in order `skills -> layer_skills / skill_revisions -> learnings`. `apply_fold_on` must lock `skills FOR UPDATE` before any row lock on `layer_skills` or `learnings` (and check `layer_skills` membership via plain `SELECT` or after locking `skills FOR UPDATE`).

#### `FBL-P05-G1-F4` — Recent-use run filtering leaks inaccessible runs, and both run links and `Open draft` link to bare HTMX fragments
- **Evidence:**
  - `TASK.md` §2.3 (lines 64–73) & §3.4 (lines 148–152)
  - `src/adapters/persistence/view_visibility.rs:L39-L63`
  - `src/adapters/http/routes/workflows/ui/runs/mod.rs:L3-L4, L40, L238-L258`
  - `src/adapters/persistence/workflow/learning_steps/review_view.rs:L286-L296`
  - `src/adapters/http/routes/workflows/ui/authoring/mod.rs:L81, L90, L118-L124`
  - `src/adapters/http/routes/workflows/ui/authoring/library.rs:L92-L94`
- **Defect:**
  1. **`view_visibility::run_levels_on` does not check channel/association or admin access:** It returns `PayloadVisibility` for any company member. Filtering recent runs only through `run_levels_on` exposes runs (workflow titles, states, run IDs) from private channels or other departments to viewers without access, and renders links that 404 for non-admins (`/ui/workflow-runs` is company-admin only; `runs/mod.rs:L3-L4`, `review_view.rs:L286`). Also, applying `LIMIT 10` before visibility filtering undercounts `run_count` and hides older accessible runs behind newer inaccessible ones.
  2. **Bare HTMX fragment URLs:**
     - `TASK.md` §2.3 links to `/ui/workflow-runs/{run_id}?company_id=...` (bare HTMX pane at `runs/mod.rs:L40`) instead of the full page `/ui/workflow-runs?company_id={company_id}&run_id={run_id}`.
     - `TASK.md` §3.4 links **Open draft** to `/ui/workflows/{wf}?company_id={company_id}&note_decision_id={decision_id}&note_index={index}` (bare HTMX pane at `authoring/mod.rs:L90`) instead of the full workspace page `/ui/workflows?company_id={company_id}&workflow_id={wf}&tab=editor&note_decision_id={decision_id}&note_index={index}`.
  3. **`Open draft` note authorization:** Loading `note_decision_id` + `note_index` in `routes/workflows/ui/authoring/mod.rs` must verify decision read access AND `!view.payload_restricted` (via `decisions().read_decision`) AND verify that the referenced note's `workflow_id == Some(workflow)` so a lower-clearance workflow manager cannot read a high-clearance pass note or attach a note from another workflow.
- **Required fix:**
  - In `learning_recent_use` and `skill_revision_recent_use`: authorize viewer access to the learning/skill first; filter candidate runs by BOTH association visibility (viewer can access the run's channel/principal/company) AND clearance (`viewer.is_owner() || viewer.access_level >= run.content_level`); compute `run_count` and `hidden_count` across all runs (not post-`LIMIT`); and render clickable `/ui/workflow-runs?company_id={company_id}&run_id={run_id}` links ONLY when `viewer.membership.administers_company()`.
  - Point **Open draft** to `/ui/workflows?company_id={company_id}&workflow_id={wf}&tab=editor&note_decision_id={decision_id}&note_index={index}`, add `note_decision_id`/`note_index` to `WorkspaceQuery` (and `PaneQuery`), and enforce `!view.payload_restricted` + `note.workflow_id == Some(workflow)`.

#### `FBL-P05-G1-F5` — `PublishDraft::equivalent` with `practice_moves` breaks idempotent publish replay
- **Evidence:**
  - `TASK.md` §1 & §4.2 (line 171)
  - `src/adapters/persistence/workflow/rows.rs:L96-L140` (`VersionRow::restore`)
  - `src/adapters/persistence/workflow/definitions.rs:L216-L221` (`publish_on`)
  - `src/application/workflow/lifecycle/definitions.rs:L87-L94` (`DefinitionService::publish`)
  - `src/adapters/http/routes/workflows/definitions.rs:L308-L325` (`publish_draft`)
  - `migrations/20260817000000_init_schema.sql:L6220-L6245` (`public.workflow_versions`)
- **Defect:**
  - `TASK.md` §4.2 adds `practice_moves` to `PublishDraft` and includes it in `PublishDraft::equivalent`, but §1 does not add a `practice_moves` column to `public.workflow_versions`.
  - When a publish request with non-empty `practice_moves` is retried with the same `command_key`, `VersionRow::restore()` can only populate `practice_moves: Vec::new()`, so `saved.request.equivalent(request)` returns `false` and rejects a legitimate idempotent retry with `AppError::Conflict`. Conversely, `publish_draft`'s `keyed_id` version derivation (`definitions.rs:L310-L316`) also omits `practice_moves`.
- **Required fix:**
  - Add `practice_moves jsonb DEFAULT '[]'::jsonb NOT NULL` (with `CHECK (jsonb_typeof(practice_moves) = 'array')`) to `public.workflow_versions`, persist canonicalized sorted `practice_moves` in `insert_version`, restore it in `VersionRow::restore()`, compare canonicalized `practice_moves` in `PublishDraft::equivalent`, and fold canonicalized `practice_moves` into `publish_draft`'s `version` `keyed_id` derivation (preserving the existing hash input when `practice_moves.is_empty()` so existing deterministic-ID tests remain unchanged).

#### `FBL-P05-G1-F6` — `practice_moves` destroys valid practices on label-only removal, allows chained moves, and breaks `decision.agent` examples
- **Evidence:**
  - `TASK.md` §4.1–§4.3 (lines 158–200)
  - `src/application/workflow/decisions.rs:L165-L211` (`model_step_teach_options`)
  - `src/adapters/persistence/workflow/learning_steps/mod.rs:L310-L342` (`extract_step_metadata`)
  - `src/adapters/persistence/learning/practices.rs:L209-L239` (`load_step_entries_on`)
- **Defect:**
  1. **Destructive label-only `Retire`:** When a step stays in the new draft (`step_removed = false`) and only a label is removed (`missing_labels` non-empty), `TASK.md` §4.2's `Retire` retires **all** active step learnings (valid rules AND valid examples) and deletes **all** step skills on `from_step`.
  2. **Chained / converging moves:** `TASK.md` §4.2 only forbids duplicate `from_step` and `from_step == to_step`. It does not reject overlap between `from_step` and `to_step` sets (`A -> B` alongside `B -> C` or `B -> Retire`), does not lock `workflow_definitions FOR UPDATE` first, and does not specify cumulative cap validation when multiple `from_step`s move into one `to_step`.
  3. **`ModelStep::Decide` (`decision.agent`) examples broken:** `TASK.md` §4.1–§4.3 treats only `ai.classify` as having valid labels and restricts example moves/rendering to `ModelStep::Classify`. Live code supports `example` learnings on BOTH `ModelStep::Classify` (output schema enum labels) and `ModelStep::Decide` (`routes.choices` keys).
- **Required fix:**
  1. Distinguish removed steps from label-only removals: when `from_step` is still a model step in `draft.source()`, `Retire` must retire ONLY active `example` learnings whose `label` is missing from `from_step`'s new labels (leaving valid rules, valid examples, and step skills intact), and reject `Move` for a non-removed step (or explicitly move only orphaned examples).
  2. Reject any overlap between `from_step` and `to_step` sets in `practice_moves`, acquire `workflow_definitions FOR UPDATE` before locking `learnings` and `layer_skills`, and validate rule/example caps and the 8-skill cap cumulatively across all moves targeting the same `to_step`.
  3. Share one `(ModelStep, valid_labels)` helper supporting both `ModelStep::Classify` (enum labels) and `ModelStep::Decide` (`routes.choices` keys) across `disappearing_step_practices`, `apply_publish_practice_moves_on`, `load_practices_on`, and workflow page orphan partitioning.

#### `FBL-P05-G1-F7` — Template & registry contract mismatches break idle retirements, `"reason": "fold_needed"`, optional `review.data.folds`, and `minimal_output`
- **Evidence:**
  - `TASK.md` §3.1–§3.3 (lines 79–139)
  - `src/application/workflow/templates/learning-review.yaml:L47, L90-L95, L191-L212`
  - `src/application/workflow/registry/learning.rs:L39-L253`
  - `src/adapters/persistence/workflow/learning_steps/apply.rs:L1070-L1077`
  - `src/adapters/persistence/workflow/learning_steps/gather.rs:L562-L588`
  - `src/adapters/http/routes/workflows/decisions.rs:L346-L350, L424-L429`
- **Defect:**
  1. **Idle retire blocked by `sources: minItems: 1`:** Retiring an idle learning (>90d, 0 runs) has no triggering signal, yet `learning-review.yaml` (`L92`, `L193`), `registry/learning.rs:L50`, `apply.rs:L1073`, and `decisions.rs:L424` all reject empty `sources`.
  2. **`"reason": "fold_needed"` fails schema validation:** `learning_change_schema()` (`registry/learning.rs:L40-L60`) sets `additionalProperties: false` and has no `"reason"` property, so emitting `"reason": "fold_needed"` in `apply_auto` will fail `learning.apply` output validation.
  3. **Optional `review.data.folds` vs `{ref: /steps/review/output/data/folds}`:** Making `folds` optional in `review.data_schema` while `apply_review` binds `folds: {ref: /steps/review/output/data/folds}` will fail ref resolution if a JSON API submitter omits `folds`. Also, `propose` guidance (`L47`) only mentions `changes` for choosing `propose_changes`, which would misroute fold-only passes (`changes: [], folds: [...]`) to `nothing_to_change`.
  4. **`gather_contract` & `minimal_output`:** `gather_contract()` sets `additionalProperties: false` on every object; `minimal_output()` (`gather.rs:L562-L588`) must include `fold_due: false` on `department_rules` and `department_chain` and `fold_skills: []`, and department `fold_due` must trigger when either `department_rules` OR `department_chain` reaches >= 75%.
- **Required fix:**
  - Allow `sources` with `minItems: 0` in schemas and allow empty `sources` for `op == "retire"` in `apply.rs::parse_change` and `decisions.rs::parse_learning_review_form` (keeping `>= 1` required for `add`, `edit`, `move_up`).
  - Add optional `"reason": {"anyOf": [{"type": "string", "enum": ["fold_needed"]}, {"type": "null"}]}` (or bounded string) to `learning_change_schema()` (and strip/preserve cleanly across review submit).
  - Require `folds` in `review.data_schema` (`required: [items, folds]`, with `parse_learning_review_form` always emitting `"folds"`, including on `reject`) AND/OR wrap `apply_review`'s `folds` input with `default: [{ref: /steps/review/output/data/folds}, {literal: []}]`; update `propose` guidance so non-empty `folds` chooses `propose_changes`.
  - Update `gather_contract()` and `minimal_output()` consistently for `fold_due` (both `department_rules` and `department_chain`), `fold_skills`, `runs_with`, `signals_after`, and `idle`.

## Batch review `FBL-P05-B1-R2` — whole phase `p05` (batch `FBL-P05-B1`)

- **Status:** `CHANGES REQUIRED` (2026-12-15)
- **Reviewer:** Reviewer (B), Fable 5.2 (`claude-fable-5-2`), medium effort; workflow `implement-opus-reviewed-2_4`.
- **Artifact:** base/HEAD `2a208483183cabf58229d4edfda9fd271556113f`, digest `15a3dffed3717056203712f948c3bbb219060e2ae28f7c2c783e0c3957c1d21a` (exclusion `plan/feedback-learning/phases/p05/docs`), confirmed before and after review.
- **Coordination:** rev 5, identical to `logs/FBL-P05-B1-R2-coord-r5.md`; `FBL-I001`–`I003` r1, `FBL-N001`–`N005`.
- **Evidence:** `logs/FBL-P05-B1-R2.evidence.json` validated by the checker; review by inspection, no reviewer test run.
- **Note:** `agent-review-notes.md` entry `FBL-P05-B1-R2` (coverage, lightly reviewed areas, test-rewrite judgement).
- **Findings** (`agent-review-findings.md`):

| ID | Kind | Severity | Summary |
| --- | --- | --- | --- |
| `FBL-P05-B1-F1` | actionable | Medium | Skill-revision usage JSON API skips the skill-view authorization. |
| `FBL-P05-B1-F2` | actionable | Medium | Publish `practice_moves` and orphan move/retire skip the p01 learning clearance rule. |
| `FBL-P05-B1-F3` | actionable | Medium-Low | Unreviewed fold routing does not bind absorbed learnings or target skill to the fold scope before showing their text to reviewers. |
| `FBL-P05-B1-F4` | actionable (verification) | Medium | Batch A evidence does not establish cascade, exact match with the prepared document, or the `proof_on` ambiguity path. |
| `FBL-P05-B1-F5` | actionable (verification) | Low-Medium | Gated converging-cap case and editor-side Open draft gating have no test or disposition. |
| `FBL-P05-B1-F6` | actionable | Low-Medium | Recent-use readers load every run and authorize one run at a time. |
| `FBL-P05-B1-F7` | actionable | Low | Review view computes `idle` differently from gather. |
| `FBL-P05-B1-S1` | optional | — | Seven non-blocking suggestions. |

## Correction recheck `FBL-P05-B1-R3` — findings `FBL-P05-B1-F1`..`F7`

- **Status:** `PASS` (2026-12-15) for digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52` (HEAD `2a208483183cabf58229d4edfda9fd271556113f`, exclusion `plan/feedback-learning/phases/p05/docs`).
- **Reviewer:** Reviewer (B), Fable 5.2; note `FBL-P05-B1-R3` in `agent-review-notes.md`.
- **Coordination:** rev 5, identical to `logs/FBL-P05-B1-R3-coord-r5.md`.
- **Evidence:** `logs/FBL-P05-B1-R3.evidence.json` validated; recheck by inspection of the correction delta and the author's retained 190/190 run.
- **Findings:** `FBL-P05-B1-F1`..`F7` fixed (see resolution history in `agent-review-findings.md`); `FBL-P05-B1-S1` optional, not taken. No new findings.
- **Recorded gaps (NOT EXERCISED, accepted):** F4(3b) committed prepare then learning change before resolution; recent-use truncation above 200 runs; denied decision via the `load_structural_note` route; association-only recent-use hiding; Playwright protocols (`FBL-N002`).

## Root acceptance — `FBL-P05-B1-R3`

- 2026-12-15: root recomputed digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52` (matches B's PASS); coordination rev 5 unchanged during review (pinned copy identical); evidence manifest valid; all notes/findings saved with dispositions; no acceptance-blocking defects. **Accepted in phase.** COORDINATION advanced to rev 6 (`FBL-N006`).
