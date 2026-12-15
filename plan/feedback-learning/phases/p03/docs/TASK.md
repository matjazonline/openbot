# Phase p03 — Analysis pass, review and auto-apply

## Metadata

- **Phase ID:** `p03`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p03/docs`
- **Original requirements:**
  - `/Users/mac02/dev/openbot/plan/feedback-learning/README.md`
  - `/Users/mac02/dev/openbot/plan/feedback-learning/03-analysis-review-and-auto-apply.md`
- **Applicable instructions:**
  - `/Users/mac02/dev/openbot/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/application/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/adapters/persistence/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/adapters/http/AGENTS.md`
  - `/Users/mac02/dev/openbot/src/adapters/http/pages/AGENTS.md`
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/feedback-learning/COORDINATION.md` (last checked rev `3`, applicable plan-wide instructions: `FBL-I001 / r1`, `FBL-I002 / r1`, `FBL-I003 / r1`; cross-phase notices: `FBL-N001`, `FBL-N002`, `FBL-N003`; pinned copy: `logs/FBL-P03-B1-G1-coord-r3.md`)
- **Worktree / branch:** `/Users/mac02/dev/openbot` on `main` (building sequentially on accepted `p01` + `p02` working tree)
- **Starting commit / baseline:** Base commit `2a208483183cabf58229d4edfda9fd271556113f`, accepted `p02` baseline digest `f9e61722a8840c1802d2867285cf215b0b23de50492e3aa7f80f2241a45659c1`; snapshot exclusions: `plan/feedback-learning/COORDINATION.md`, `plan/feedback-learning/phases/p01/docs`, `plan/feedback-learning/phases/p02/docs`, `plan/feedback-learning/phases/p03/docs`
- **Prerequisites:** `p01` (`accepted`), `p02` (`accepted`)
- **Conversation IDs & settings:**
  - Root / Author (A): `ddae2b0c-4a52-4aee-b854-8f0a7c58a613`, Gemini 4 Neon (High)
  - Reviewer (B): `ea7dd19b-1680-4939-a359-d9d422461bc9`, fresh Phase `p03` subagent (fallback `gemini-4-neon-high` via `invoke_subagent`, `TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`). Boundary quota check (`agy usage --json` @ 2026-12-14T17:50): `Claude and GPT models` `3p-weekly = 0%` (resets `2026-12-20T09:31:20Z`), `3p-5h = disabled`; `Gemini Models` `gemini-weekly = 27.4%`, `gemini-5h = 76.7%` -> pre-authorized fallback to Gemini 4 Neon (High).
- **Owned paths / contracts:**
  - `migrations/20260817000000_init_schema.sql`, `.sqlx/`
  - `src/domain/entities/{learning.rs,schedule.rs}`
  - `src/application/learning/`
  - `src/application/use_cases/builtin_agent_library.rs`
  - `src/application/workflow/{learning_steps.rs,completion.rs,exactness.rs,exactness_tests.rs,actions/failure.rs,registry/{mod.rs,families.rs,learning.rs,metadata.rs,examples.rs,help.rs,tests.rs,runtime_tests.rs},sample/dispatch.rs,templates/{catalogue.rs,learning-review.yaml}}`
  - `src/adapters/persistence/{learning/,workflow/{learning_steps.rs,learning_pass_tests.rs,learning_signals.rs,admission_write.rs,schedules.rs,decisions/read.rs,storage_retention_eligible.sql}}`
  - `src/infra/workflow.rs`, `src/infra/workflow/services.rs`
  - `src/adapters/http/{pages/{learning.rs,schedules.rs,workflow_decision.rs,workflow_decision/forms.rs,workflow_decision/tests.rs,workflow_runs/mod.rs},routes/{learning/,ui_schedules.rs,workflows/decisions.rs}}`
  - `scripts/tests/workflow-decisions.mjs`
- **Resources:** Dedicated phase test database `open_bots_learning_p03` (created/migrated/dropped for verification; local dev DB `open_bots_openbot` reset before `cargo sqlx prepare -- --all-targets`).
- **Status:** `accepted` — `FBL-P03-B1-R1` / `FBL-P03-R3` **PASS** (`f63c0bbdcb84f6518476de55726685de0dcd055cfd1c8e530adde53f2c5e8de2`). Phase `p03` Reviewer (B) terminated.
- **Next action:** Advance sequentially to Phase `p04` (`04-versioned-skills-on-every-layer.md`).

## Batch plan

Single cohesive phase batch `FBL-P03-B1` covering Batches A–C of `03-analysis-review-and-auto-apply.md`:
- **Batch A:** Step kinds `learning.gather` and `learning.apply` in registry + compiler check (`approval_step` strictly earlier `decision.human`) + exactness/metadata/examples/help + durable fenced transactional handlers + idempotent receipts + retention guards + self-capture exclusion + context-limit budget test.
- **Batch B:** `learning-review.yaml` template + catalogue entry, `learning-analyst` library agent, department enabling/disabling + 1h/6h/24h pass interval + Learning section status/interval/analyst controls, generic schedules page read-only link for pass schedules, and Decision page learning-proposal review view (CSP-compliant client validation + Reject unblocking) + browser protocol.
- **Batch C:** Authority revocations, outsider/public-desk rules, and all 6 real concurrent race tests + `move_up` vs parent cap race + retention/self-capture/shared-source tests (`learning_pass_*`) plus `FBL-N003` source-run cascade deletion assertion.

## Architecture Gate `FBL-P03-B1-G1 / rev 2`

*(Addresses all 8 findings from `FBL-P03-R1`.)*

### 1. Schema additions (`migrations/20260817000000_init_schema.sql`, edited in place per `FBL-I001`)

1. **`departments` columns:**
   - `learning_pass_run_id uuid` + FK `(company_id, learning_pass_run_id) REFERENCES public.workflow_runs(company_id, id) ON DELETE SET NULL (learning_pass_run_id)`.
   - `learning_pass_workflow_id uuid` + FK `(company_id, learning_pass_workflow_id) REFERENCES public.workflow_definitions(company_id, id) ON DELETE SET NULL (learning_pass_workflow_id)`.
   - `learning_pass_binding_id uuid` + FK `(company_id, learning_pass_binding_id) REFERENCES public.workflow_bindings(company_id, id) ON DELETE SET NULL (learning_pass_binding_id)`.
   - `learning_pass_schedule_id uuid` + FK `(company_id, learning_pass_schedule_id) REFERENCES public.channel_schedules(company_id, id) ON DELETE SET NULL (learning_pass_schedule_id)` + partial unique index `departments_learning_pass_schedule_unique ON (company_id, learning_pass_schedule_id) WHERE learning_pass_schedule_id IS NOT NULL`.
   - `learning_analyst_agent_id uuid` + FK `(company_id, learning_analyst_agent_id) REFERENCES public.agents(company_id, id) ON DELETE SET NULL (learning_analyst_agent_id)`.
   - `learning_last_skipped_above_level integer NOT NULL DEFAULT 0` (`CHECK (learning_last_skipped_above_level >= 0)`).
   - `learning_last_signals_dropped bigint NOT NULL DEFAULT 0` (`CHECK (learning_last_signals_dropped >= 0)`): snapshot of `(cap drops + deferral drops)` captured when `learning.gather` runs and resets `learning_signals_dropped = 0` (`FBL-N003`).
   - Pass interval is stored **only** in `channel_schedules.interval_seconds` (`3600 | 21600 | 86400`), with no second copy on `departments`.

2. **`workflow_runs` column:**
   - `is_learning_pass boolean NOT NULL DEFAULT false`: set `true` at admission in `admission_write::create` whenever the bound compiled workflow contains a `learning.gather` step (the same check that selects `LEARNING_PASS_DEADLINE_SECONDS`).
   - Used as the single authoritative exclusion guard against self-referential signal capture and `teach_options` (`FBL-P03-R1` #4):
     - `learning_signals::run_desk_learning_enabled_on` requires `AND NOT run.is_learning_pass` (which suppresses both `propose_learning` tool offering and `decisions/read.rs::teach_options` on learning-pass runs).
     - `learning_signals::capture_signal_on` selects `run.is_learning_pass` and returns `CaptureOutcome::Skipped` when `true` (blocking `decision_feedback`, `teach`, `suggestion`, and `run_failure` capture on learning-pass runs).

3. **`public.learning_sources`:**
   - Columns: `(company_id uuid NOT NULL, learning_id uuid NOT NULL, signal_id uuid NOT NULL, created_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL)`.
   - `PRIMARY KEY (company_id, learning_id, signal_id)`.
   - Composite FKs: `company_id -> companies(id) ON DELETE CASCADE`, `(company_id, learning_id) -> learnings(company_id, id) ON DELETE CASCADE`, `(company_id, signal_id) -> learning_signals(company_id, id) ON DELETE CASCADE`.
   - Secondary index `learning_sources_signal_idx ON (company_id, signal_id)`.

4. **`public.learning_step_receipts`:**
   - Durable execution-scoped idempotency receipts for `learning.gather` and `learning.apply` so worker crash/retry between handler commit and `complete_io` replays the exact committed output without double-claiming, false `busy`, duplicate learnings, or false `learning.changed`.
   - Columns: `(company_id uuid NOT NULL, run_id uuid NOT NULL, execution_id uuid NOT NULL, step_kind text NOT NULL, output jsonb NOT NULL, raised_content_level public.access_level NOT NULL DEFAULT 0, created_at timestamptz DEFAULT CURRENT_TIMESTAMP NOT NULL)`.
   - `PRIMARY KEY (company_id, run_id, execution_id)`, `CHECK (step_kind IN ('learning.gather', 'learning.apply'))`, FK `(company_id, run_id) -> workflow_runs(company_id, id) ON DELETE CASCADE`, FK `(company_id, run_id, execution_id) -> workflow_executions(company_id, run_id, id) ON DELETE CASCADE`.

5. **`learning_signals_author_shape_check` widening for `move_up`:**
   - Allow `(kind = 'suggestion' AND (author ->> 'actor_type') IN ('agent', 'system'))` so `move_up` inserts a parent `suggestion` signal authored by the pass (`LearningSignalAuthor::system("Learning pass")`).

6. **90-day workflow run retention guards (`src/adapters/persistence/workflow/storage_retention_eligible.sql`, `FBL-P03-R1` #3):**
   - `learnings_pass_run_fk` and `learnings_decision_fk` are `NO ACTION` and immutable non-null for `automatic`/`reviewed` rows.
   - Add two tree-wide `NOT EXISTS` guards in `storage_retention_eligible.sql` excluding any root run tree where any run in the tree is referenced by `learnings.pass_run_id` or has a `workflow_decisions` row referenced by `learnings.decision_id`, preventing `23503` FK crashes in `retire_tree`.

### 2. Global Lock-Order DAG (Deadlock-Free across All Writers, `FBL-P03-R1` #1 & #2)

All transactional writers touching learning state obey this strict partial order:

```text
[Outer tx prefix (disjoint across classes)]:
  - Management writes (`learning/writes.rs`, `schedules.rs`):
      users (FOR SHARE) -> companies (FOR NO KEY UPDATE)
  - Workflow handlers (`learning.gather`, `learning.apply`, `capture_signal_on`):
      companies (FOR SHARE via runtime::facts) -> own workflow_runs/executions (FOR UPDATE)
  (Note: `companies FOR NO KEY UPDATE` and `companies FOR SHARE` are compatible;
   management writes never lock `workflow_runs`, and workflow handlers never lock `users`.)

[Optional advisory lock (acquired BEFORE any `departments` lock)]:
  - `pg_advisory_xact_lock(hashtextextended('learning_signals:' || company || ':' || dept, 0))`
    - Taken by `capture_signal_on` for its target department `dept` BEFORE `UPDATE departments` (at 500 cap).
    - Taken by `learning.apply` when `inputs.changes` contains any `move_up` for `D.parent_id` BEFORE locking `departments`, then re-verifying `D.parent_id == Some(locked_parent)` after locking `departments` (bounded retry on concurrent reparent).

[Scope locks (strict global order)]:
  1. `departments` in `ORDER BY id ASC` (`FOR UPDATE` or `FOR SHARE`)
  2. `channels` in `ORDER BY id ASC` (`FOR UPDATE`)
  3. `workflow_definitions` in `ORDER BY id ASC` (`FOR UPDATE`)
```

Required alignment in existing `src/adapters/persistence/learning/writes.rs`:
- Update `lock_desk_and_authorize_on` so it reads `channel.department_id` non-locking, authorizes `ManagementTarget::Unit(dept_id)`, locks `departments WHERE company_id = $1 AND id = $2 FOR SHARE` **before** locking `channels WHERE company_id = $1 AND id = $2 FOR UPDATE`, and re-verifies `channel.department_id == Some(dept_id) && channel.kind == 'desk'` under the locks.
- In `learning.apply`, compute the full `departments` lock set before locking `departments`: D's chain (ancestors + D + descendants) **plus** the `department_id` of every desk holding an active binding of any step-scoped `workflow_id` referenced in `inputs.changes` (so a concurrent `set_department_mode(D2)` on a sibling department `D2` that also binds the same workflow is strictly serialized with `learning_mode_effective`). Then lock `departments (ORDER BY id ASC FOR UPDATE)` -> `channels (ORDER BY id ASC FOR UPDATE)` (all desks of D + all desks with active bindings of referenced workflows) -> `workflow_definitions (ORDER BY id ASC FOR UPDATE)`. After locking, re-check active desk bindings of referenced workflows; if a newly activated binding appeared on an unlocked desk/department, rollback to savepoint and retry once with the expanded lock set.
- In `learning.apply` reviewed mode, read submitter authority via non-locking `authority::authorize_person_read_on` + `administration::management_role_on` (never `management::authorize_target_on`, which would take `users FOR SHARE` after `workflow_runs FOR UPDATE`).

### 3. Step registry, compiler gate, exactness & runtime handlers (`Batch A`)

1. **Registry & classification:**
   - Add `"learning.gather"` and `"learning.apply"` to `registry::TYPES` (28 -> 30) and bump `CONTRACT_REVISION` (`workflow-catalogue-v1.13`).
   - `completion::is_io_kind`: include `"learning.gather" | "learning.apply"`.
   - `exactness::step_accounting`: `"learning.gather"` -> `StepAccounting::RaisingRead`; `"learning.apply"` -> `StepAccounting::Receipt`.
   - `actions::failure::marker_owned_effect_kind`: include `"learning.gather" | "learning.apply"` (sole effects + durable receipt in `learning_step_receipts` commit atomically inside one lease-fenced DB transaction with no external I/O, matching `watch.skip_item`).
   - `registry::metadata`: add `CapabilityRequirement::{LearningRead, LearningWrite}`, classify both as `DurableWrite` (`RecoveryMode::LogicalIdempotencyReceiptReconciliation`).
   - `sample::dispatch.rs`, `registry/{examples,help,tests,runtime_tests}.rs`, `exactness_tests.rs`, `infra/workflow.rs` (`ProductionHandler`).

2. **Schemas & compiler check (`src/application/workflow/registry/learning.rs`):**
   - **`learning.gather`**:
     - Input: `{max_signals: literal integer 1..=25}`.
     - Output: `{state: "ready" | "empty" | "busy", department_id, department_name, parent_department?, review_deadline, signals, learnings, desks, steps, caps, skipped_above_level}`.
       - `signals`: array of `{id, kind, text (<=2048 UTF-8 bytes), reason?, scope_hint?, expected_label?, channel_id, workflow_id?, step_key?, external, access_level, deferrals, created_at}`.
       - `learnings`: array of active learnings of D, each desk of D, and each `(workflow_id, step_key)` referenced by a claimed signal (filtered to `access_level <= read_ceiling`).
       - `desks`: array of `{id, slug, name, effective_mode, is_public}` for desks of D.
       - `steps`: array of `{workflow_id, step_key, step_type, labels}` for steps referenced by claimed signals (extracted from each workflow's latest published version).
       - `caps`: `{department_rules: {used, cap}, department_chain: {used, cap}, desks: [...], steps: [...]}`.
       - `review_deadline`: RFC3339 timestamp `clock_timestamp() + interval '7 days'`.
   - **`learning.apply`**:
     - Input: `{changes: array[<=20], handled: array[<=50] of uuid, approval_step?: literal step_id}`.
     - Compiler gate (`validate_learning_apply_steps` called from `registry::compile` right after `watch::validate_watch_skip_inputs`): when `approval_step` is present, it MUST be a literal string naming an existing step in the same workflow whose `step_type == "decision.human"` AND that strictly dominates the `learning.apply` step in the workflow DAG (`approval_step != self`, and removing `approval_step` makes `learning.apply` unreachable from `entry`).
     - Change item shape: `{op: "add" | "edit" | "retire" | "move_up", scope: {kind: "department" | "desk" | "step", department_id?, channel_id?, workflow_id?, step_key?}, target?: uuid, kind: "rule" | "example", text?: string, label?: string, level?: 0..=9, sources: [uuid..], rationale: string, keep?: bool}`.
     - Output: `{applied, needs_review, refused, needs_review_signal_ids}`.
       - `needs_review` items carry `{op, scope, scope_label, target?, kind, current_text?, text?, label?, level, sources: [uuid..], external, max_source_level, rationale, digest}` — strictly **no** raw source text, `run_id`, or `decision_id` (`FBL-P03-R1` #7).

3. **Run deadline for learning passes (`admission_write.rs`):**
   - Set `LEARNING_PASS_DEADLINE_SECONDS: i32 = 8 * 24 * 60 * 60` (8 days) and `is_learning_pass = true` in `admission_write::create` when the admitted workflow's compiled graph contains a `learning.gather` step, so the 7-day `review` deadline (`gather.review_deadline`) is never clamped to 24h.

4. **Handler semantics (`src/adapters/persistence/workflow/learning_steps.rs`):**
   - **Shared entry:** `WriteBound::within` -> `runtime::facts(tx, action(claim))` -> `lease::lock_fence` -> `ensure_live` -> replay check on `learning_step_receipts` -> resolve run's desk `channel_id` (`kind = 'desk'`) and owning department D (refuse `learning.scope_unavailable` if run has no desk or D is archived).
   - **`learning.gather`:**
     1. Lock D (`departments WHERE company_id = $1 AND id = $2 FOR UPDATE`).
     2. If `D.learning_pass_run_id` names another run (`!= this_run`) with `workflow_runs.state IN ('queued', 'running', 'waiting')`, save receipt `{state: "busy", ...}` and commit without overwriting `D.learning_pass_run_id`.
     3. Set `D.learning_pass_run_id = this_run`.
     4. Return deferred signals of D (`state = 'claimed'` whose `pass_run_id IS NULL` OR whose `pass_run_id` run has `state NOT IN ('queued', 'running', 'waiting')`), locked `ORDER BY created_at, id FOR UPDATE`: if `deferrals + 1 >= 2` -> `state = 'dropped', deferrals = deferrals + 1, handled_at = clock_timestamp()` (count as `deferral_dropped`); else -> `state = 'pending', pass_run_id = NULL, deferrals = deferrals + 1`.
     5. Snapshot `learning_last_signals_dropped = learning_signals_dropped + deferral_dropped` and reset `learning_signals_dropped = 0`.
     6. Compute `read_ceiling = memory_steps::read_ceiling_for(tx, claim.fence)`.
     7. Count pending signals of D with `access_level > read_ceiling` as `skipped_above_level`; persist `D.learning_last_skipped_above_level = skipped_above_level`.
     8. Claim up to `max_signals` pending signals of D with `access_level <= read_ceiling` `ORDER BY created_at ASC, id ASC FOR UPDATE SKIP LOCKED` -> update to `state = 'claimed', pass_run_id = this_run`.
     9. If 0 claimed -> save receipt `{state: "empty", ...}` and commit (0 LLM calls).
     10. Load context (active learnings `<= read_ceiling`, desks, steps, caps, parent department); raise `workflow_runs.content_level` to `max(max_claimed_signal_level, max_loaded_learning_level)`. Truncate signal text in output to `2048` UTF-8 bytes. Save receipt & commit.
   - **`learning.apply` (`FBL-P03-R1` #5 & #6):**
     1. Acquire locks per §2 global DAG (`advisory_lock(parent_id)` if any `move_up` -> `departments (ORDER BY id)` -> `channels (ORDER BY id)` -> `workflow_definitions (ORDER BY id)`).
     2. **Reviewed mode (`approval_step: Some(step_name)`):**
        - Read the immutable submitted decision row directly from `workflow_decisions` JOIN `workflow_executions` (`WHERE execution.step_id = $approval_step AND decision.subject_kind = 'business' ORDER BY execution.activation DESC LIMIT 1`). Require `submitted_at IS NOT NULL AND choice = 'approve' AND submitted_by IS NOT NULL`; else fail step terminally with `learning.approval_required`.
        - Parse `decision.data->'items'` (filtering out `keep == false`) into a **multiset** `BTreeMap<digest, count>` of canonical item digests (`sha256` of normalized `{op, scope, target, kind, text, label, level, sources, rationale}`).
        - Resolve `submitted_by` principal -> `user_id` + current access level via non-locking `authority::authorize_person_read_on`, and verify current scope management via `administration::management_role_on`.
        - For each change in `inputs.changes` (skipping `keep == Some(false)`):
          - Consume one copy of its canonical digest from the DB-approved multiset (if absent or already consumed, refuse `learning.unapproved_change`).
          - Validate scope, target, sources (claimed by this run), text (1..=512 UTF-8 bytes trimmed), label rules, and `move_up` constraints.
          - Verify submitter currently manages the item's scope (else refuse `learning.not_authorized`).
          - Clearance checks: for `edit`/`retire`, require submitter clearance for `target.access_level`; for `add`/`edit`/`move_up`, require submitter clearance for `new_level`; if `new_level < max_source_level`, accept ONLY if submitter is cleared for `max_source_level` (`is_owner || access_level >= max_source_level`, else refuse `learning.level_below_source`).
          - Enforce 01 caps (`department: 12`, `chain: 24`, `desk: 12`, `step rules: 12`, `step examples: 12`) -> refuse with `learning.cap_reached` / `learning.chain_cap_reached` when exceeded.
     3. **Automatic mode (`approval_step: None`):**
        - Compute `read_ceiling = memory_steps::read_ceiling_for(tx, claim.fence)`.
        - Validate each item:
          - Scope is D, a desk of D, or a step of a workflow with an active binding on a desk of D. (`move_up` MUST have `scope = department(D)` and `D.parent_id.is_some()`, else refuse `learning.invalid_scope` / `learning.no_parent_department`.)
          - `target` (for `edit`/`retire`) is an active learning of that scope with `target.access_level <= read_ceiling` (else refuse `learning.level_above_ceiling` so above-ceiling text is never leaked into `needs_review`; if `target.access_level > content_level`, raise `workflow_runs.content_level` before embedding `current_text`).
          - `sources` non-empty and all `state = 'claimed' AND pass_run_id = this_run`.
          - Text, label, `rationale` (for `move_up`, truncated to 500 chars then `.trim()`, must be non-empty else refuse `learning.invalid_rationale`), and `level >= max_source_level`.
        - Auto-apply eligibility (all must hold, else route to `needs_review`):
          - Scope mode == `auto`:
            - `department` (including `move_up`): `D.learning_mode == 'auto'`.
            - `desk`: `learning_mode_effective(company, desk_id) == 'auto'` (public desks always `'review'`).
            - `step`: every desk across the company with an active binding of `workflow_id` (`workflow_bindings.active = true AND channel_id IS NOT NULL`) has `learning_mode_effective == 'auto'` (and at least one active binding sits on a desk of D).
          - Zero sources have `external == true`.
          - Run's `run_as` user currently manages the item's scope (`administration::management_role_on`).
          - For `add` (not `move_up`): 01 cap check passes (if cap reached -> route to `needs_review`).
     4. **Apply mutations:**
        - `add`: insert `learnings` (`origin = 'automatic'` + `pass_run_id` or `origin = 'reviewed'` + `decision_id`, `created_by` = run_as or submitter provenance) + `learning_sources`.
        - `edit`: guarded `UPDATE learnings SET state='retired', retired_at=clock_timestamp(), retired_by=..., retired_reason='superseded' WHERE company_id=$1 AND id=$2 AND state='active'` -> 0 rows => refuse `learning.changed`; else insert replacement (`replaces_id = target`) + `learning_sources`.
        - `retire`: guarded `UPDATE learnings SET state='retired', retired_at=clock_timestamp(), retired_by=..., retired_reason='manual' WHERE company_id=$1 AND id=$2 AND state='active'` -> 0 rows => refuse `learning.changed`.
        - `move_up`: under already-held advisory lock for `parent_id`, check `< 500` pending on `parent_id` (else increment `parent.learning_signals_dropped`), insert `learning_signals` in `parent_id` (`kind = 'suggestion'`, `channel_id = pass_desk_id`, `run_id = this_run`, `text`, `reason = rationale_trimmed_500`, `scope_hint = 'department'`, `author = LearningSignalAuthor::system("Learning pass")`, `external = any_source_external`, `access_level = item.level`).
     5. **Mark signals handled (`FBL-P03-R1` #5):**
        - Compute `still_needed = union(item.sources for item in needs_review)`.
        - Mark every signal ID in `(applied_source_ids ∪ inputs.handled) \ still_needed` as `state = 'handled', handled_at = clock_timestamp()` (guarded `WHERE state = 'claimed' AND pass_run_id = this_run`). Thus a signal shared across an auto-applied item and a `needs_review` item remains `claimed` until `apply_review` or `reject_close` settles it!
     6. Save durable receipt in `learning_step_receipts` & commit.

### 4. Template `learning-review.yaml`, `learning-analyst` agent, enabling & intervals (`Batch B`)

1. **Template (`src/application/workflow/templates/learning-review.yaml` + `catalogue.rs`):**
   - `LEARNING_REVIEW = "learning-review"`, `workflow_id: 00000000-0000-0000-0000-000000000004`, revision `1`.
   - `input_schema`: `{scheduled_for: string}` (compatible with `ScheduleTriggerInput::representative()`).
   - Flow: `gather` (`learning.gather {max_signals: 25}`) -> `check_gather` (`decision.rule`: `state == "ready"` -> `propose`, default `$end`) -> `propose` (`decision.agent`, `agent: {literal: learning-analyst}`, tool-free, fixed guidance + gather output, `data_schema: {changes[<=20], handled[], notes[<=5]}`, choices `propose_changes -> apply_auto`, `nothing_to_change -> close`) -> `close` / `apply_auto` -> `check` (`decision.rule`: `needs_review == []` -> `$end`, default `review`) -> `review` (`decision.human`, `reviewers: [lead, reviewer]`, `reviewers_follow_role: true`, `deadline: {ref: /steps/gather/output/review_deadline}`, `data_schema: {items: array[minItems: 0, maxItems: 20]}`, `choices: {approve: apply_review, reject: reject_close}`) -> `apply_review` (`learning.apply` with `approval_step: review`, `handled: needs_review_signal_ids`) / `reject_close` (`learning.apply` with `changes: []`, `handled: needs_review_signal_ids`).
   - `limits: {max_steps: 20, max_context_bytes: 524288}` (512 KiB, verified by worst-case 25-signal + capped-learnings budget test, `FBL-P03-R1` #8).

2. **Built-in library agent `learning-analyst` (`builtin_agent_library.rs`):**
   - Stable UUID `LEARNING_ANALYST_ID` + slug `"learning-analyst"`, installed alongside `agent-builder` in `install_builtin_agent_library`, tool-free (`tool_bindings: Some(vec![])`), prompt encoding all 6 clauses from `03` Batch B #2.

3. **Enabling, disabling, analyst selection & 1h/6h/24h interval (`LearningUseCases` + `adapters/persistence/learning/`):**
   - Allowed pass intervals: `3600` (1 hour, default), `21600` (6 hours), `86400` (24 hours). Any other value refused with `AppError::BadRequest("learning.interval_unsupported: ...")`. Stored **only** in `channel_schedules.interval_seconds`.
   - **Pass desk resolution:** reuse `D.learning_pass_binding_id`'s desk if still active in D -> else `workflow_provisioning_commands` (`department:{D.id}`) -> else (company root / bare test department) the desk being enabled or earliest non-public desk of D -> else refuse `learning.scope_unavailable`. Always check `association::authorize_association` for the enabling manager -> refuse `binding.run_as_cannot_see_desk` if they cannot see that desk.
   - **Analyst resolution:** optional caller-selected `analyst_agent_id` (active company agent with a keyed model connection in reach of D) -> else `D.learning_analyst_agent_id` if still valid -> else find/create company copy of `learning-analyst` on first use (using unit/company default keyed model connection; refuse clearly if none).
   - **Lifecycle:** when `any_enabled` (D mode != `off` OR any desk of D has effective mode != `off`), ensure workflow/version/active binding (`run_as = actor`) + enabled interval schedule (`next_run_at = now + interval`). When `!any_enabled`, disable schedule + deactivate binding without cancelling in-progress passes. Interval changes (`manages_unit`) update `channel_schedules.interval_seconds` and recompute `next_run_at = now + interval` without disturbing any in-progress pass.
   - **Existing `p01`/`p02` tests:** Update `LearningFixture::on` (`learning/tests.rs`), `learning_capture_tests.rs`, and `routes/learning_tests.rs` to seed a keyed model connection and install the built-in library so the strict enabling invariant holds everywhere with zero test bypasses.

4. **Generic schedules page & API protection (`schedules.rs`, `pages/schedules.rs`, `routes/ui_schedules.rs`, `FBL-P03-R1` #8):**
   - Expose `ChannelSchedule.learning_department_id: Option<Uuid>` (joined from `departments.learning_pass_schedule_id`).
   - Refuse `SchedulePersistence::{update, delete, set_enabled}` on learning-pass schedules with `AppError::BadRequest("learning.schedule_managed_by_department: ...")`.
   - On `pages/schedules.rs` & `ui_schedules.rs`: list the pass schedule and its runs, omit Edit / Pause / Delete buttons, link via plain `<a href="/ui/departments/{dept_id}?company_id={company_id}&amp;tab=learning">` ("Manage in Department Learning"), and render the read-only redirect notice with no edit form if `/ui/schedules/{id}/edit` is requested directly.

5. **Learning section status & controls (`pages/learning.rs`, `routes/learning/`):**
   - Pass configuration card: analyst agent selector (company agents with keyed model connections + current `learning-analyst`), pass interval selector (`1 hour` / `6 hours` / `24 hours`), next pass time (`next_run_at`).
   - Last pass status: timestamp, outcome, applied count, review link (`/ui/workflow-decisions/{decision_id}`), `skipped_above_level`, dropped signals (`signals_dropped + last_signals_dropped`).

6. **Decision page learning-proposal review view (`pages/workflow_decision/`, `pages/workflow_runs/mod.rs`, `routes/workflows/decisions.rs`, `scripts/tests/workflow-decisions.mjs`, `FBL-P03-R1` #7):**
   - Parallel to `BlueprintReview`: `shows_learning_review(view)` checks `!view.payload_restricted && view.subject == DecisionSubject::Business && view.proposal.get("kind").and_then(Value::as_str) == Some("learning_review")`.
   - When `shows_learning_review(view)` is true, replace `<pre>{proposal}</pre>` with the structured learning-review panel (retaining the SHA-256 artifact digest).
   - Server loads `LearningReviewView` for `(company, actor, decision)` resolving per-item live current text (for `edit`/`retire`), allowed scope options (department/desk/step for `rule`; step-only for `example`; read-only locked scope for `edit`/`retire`/`move_up`), `label` (rendered & preserved for `example`), outsider badge, read-only `notes`, and per-source visibility (linking to `/ui/workflow-decisions/{decision_id}` or `/ui/workflows/runs/{run_id}` only where the viewer may open that desk/run, otherwise `"source restricted"` without leaking restricted IDs or text).
   - Form handling (`data_mode == "learning_review"`):
     - On `choice == "reject"`: `submission_body` submits `json!({"items": []})` directly so invalid edited text never blocks `Reject`.
     - On `choice == "approve"`: `submission_body` includes only kept (`keep == "1"`) items, so unchecking an invalid item unblocks `Approve`.
   - Client-side validation (strict CSP `script-src 'self'`, zero inline `<script>` / `oninput`): add the event-delegated validation handler (using `TextEncoder` for exact 512-byte UTF-8 length, non-empty text, required `example` label, level bounds) to the served external script (`WORKFLOW_RUNS_SCRIPT` / `ui.js` loaded by `base_layout`), keeping `Approve` disabled while any kept item fails validation and `Reject` always enabled.
   - Audit all new HTML classes against `assets/app.css` (0 missing per `FBL-N002`).

### 5. Planned focused verification (`learning_pass_*` + gates)

- `cargo fmt --all -- --check && git diff HEAD --check`
- `SQLX_OFFLINE=true cargo clippy --locked --offline --all-targets -- -D warnings`
- `SQLX_OFFLINE=true cargo test --locked --offline --test source_modules`
- Fresh DB `open_bots_learning_p03`: `sqlx migrate run` + `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`
- Template compile & publication tests (`templates::`, `workflow_registry_`, `builtin_agent_library`, `exactness`, `schedule_pages_only_target_routed_paths`)
- Decision page unit tests + static Tailwind/daisyUI class audit against `assets/app.css` + `scripts/tests/workflow-decisions.mjs` protocol update (Playwright/Tailwind CLIs marked `NOT EXERCISED` per `FBL-N002`)
- `learning_pass_` DB tests covering:
  - empty pass = 0 LLM calls;
  - busy;
  - deferral and drop at 2 deferrals;
  - level ceiling + `skipped_above_level` + `target.access_level > read_ceiling` guard;
  - auto rules per scope, including step scope across two desks with different modes (and sibling-department desk mode);
  - outsider items always go to review;
  - public desk never auto-applies;
  - reviewed apply reads DB decision, refuses forged/duplicated `changes`, enforces 01 caps, enforces submitter clearance for target/new/lowered level;
  - `move_up` creates parent suggestion + trims 500-char rationale;
  - shared source signal across auto-apply and review stays `claimed` until review settles (`FBL-P03-R1` #5);
  - self-capture exclusion: learning-review decision has `teach_options == None`, decision feedback & pass failure capture 0 signals (`FBL-P03-R1` #4);
  - 90-day retention protects runs referenced by `learnings.pass_run_id` and `learnings.decision_id` (`FBL-P03-R1` #3);
  - interval 1h/6h/24h validation (e.g. 2h refused with `learning.interval_unsupported`), non-manager 404, `next_run_at` update without touching in-progress pass, generic schedules API refusal & page renders link with no edit form;
  - idempotent replay of both `learning.gather` and `learning.apply`;
  - context-limit budget test (25 × 2 KiB signals + capped learnings <= `learning-review.yaml` `max_context_bytes` and `MAX_WORK_NODES`);
  - authority revocations (`run_as` lost management -> review; reviewer lost management -> refused);
  - all 6 Batch C real concurrent races + `move_up` vs parent 500-cap capture race (`FBL-P03-R1` #2);
  - `FBL-N003` explicit source-run cascade deletion assertion on `learning_signals`.
- Regression sweep: `learning_` (`p01` + `p02` + `p03`), `schedule_`, `workflow_decision`, `exactness`, `watch_skip`.

## Decisions

- `FBL-P03-D1`: Architecture Gate `FBL-P03-B1-G1 / rev 2` **PASS** (`FBL-P03-R2`), incorporating all 8 findings from `FBL-P03-R1` (lock-order DAG, retention FK guards, `workflow_runs.is_learning_pass` self-capture exclusion, shared-source `claimed` preservation, DB-verified reviewed multiset + caps + clearance, CSP-compliant Decision review view + unblocked Reject, `?tab=learning` generic schedules link + 512 KiB `max_context_bytes`).
- `FBL-P03-D2`: In `src/adapters/persistence/workflow/learning_steps/mod.rs::lock_fenced_facts`, acquire `lease::lock_fence` (`companies FOR NO KEY UPDATE` -> `workflow_runs/executions/jobs FOR UPDATE`) directly instead of `http::runtime::facts`. This fixes two real defects caught during `FBL-P03-B1` verification: (1) avoids `management::authorize_run_with_locks` crashing `learning.gather`/`learning.apply` when `run_as` loses department management (routing items to `needs_review` as required by `03` instead), and (2) eliminates a `companies FOR SHARE -> FOR NO KEY UPDATE` lock-upgrade deadlock between concurrent passes (`learning_pass_race_two_passes_start_together`) while never locking `users FOR SHARE`.

## Evidence

- **Round:** `FBL-P03-B1-R1`
- **Snapshot:** base `2a208483183cabf58229d4edfda9fd271556113f`, digest `f63c0bbdcb84f6518476de55726685de0dcd055cfd1c8e530adde53f2c5e8de2` (exclusions: `plan/feedback-learning/COORDINATION.md`, `plan/feedback-learning/phases/p01/docs`, `plan/feedback-learning/phases/p02/docs`, `plan/feedback-learning/phases/p03/docs`)
- **Pinned coordination:** `logs/FBL-P03-B1-R1-coord-r3.md` (`COORDINATION.md` rev `3`)
- **Evidence manifest:** `logs/FBL-P03-B1-R1.evidence.json` (validated with both `implement-neon-reviewed-2-4/scripts/check-evidence.py` and `scripts/check-workflow-evidence.py`: `{"FAIL": 0, "NOT EXERCISED": 1, "PASS": 6}`)
- **Retained logs (`logs/`):**
  - `FBL-P03-B1-tests.txt` — `232 passed; 0 failed; 0 ignored` on fresh migrated DB `open_bots_learning_p03` + isolated `own_database()` per `learning_pass_*` test (24 `learning_pass_*` tests including all 7 real concurrent `Barrier` races + full `p01`/`p02`/template/registry/schedule/decision/exactness/watch_skip suites)
  - `FBL-P03-B1-migrate.txt` & `FBL-P03-B1-sqlx-prepare-check.txt` — fresh `sqlx migrate run` + `cargo sqlx prepare --check -- --all-targets` (`PASS`, temp DB dropped)
  - `FBL-P03-B1-clippy.txt` — `cargo clippy --locked --offline --all-targets -- -D warnings` (`PASS`, 0 warnings)
  - `FBL-P03-B1-source-modules.txt` — `cargo test --locked --offline --test source_modules` (`8 passed; 0 failed`)
  - `FBL-P03-B1-fmt-diff.txt` — `cargo fmt --all -- --check && git diff HEAD --check` (`PASS`)
  - `FBL-P03-B1-css-audit.txt` & `FBL-P03-B1-mjs-syntax.txt` — 72 added/edited class tokens in `p03` pages diff audited vs `assets/app.css` (`0 missing`); `node --check scripts/tests/workflow-decisions.mjs` (`PASS`); Tailwind/Playwright CLIs marked `NOT EXERCISED` (`node_modules/` absent per `FBL-N002`).
