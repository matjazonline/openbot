# Phase `p05` reviewer findings (Reviewer B)

Common context for every entry below unless stated otherwise:

- Date 2026-12-15; workflow `implement-opus-reviewed-2_4`; phase `p05`; batch `FBL-P05-B1`;
  stage: batch review; review-round note `FBL-P05-B1-R2` (`agent-review-notes.md`).
- Records: `TASK.md` (Rev 2 + section 6), `REVIEW.md`.
- Reviewer: Fable 5.2 (`claude-fable-5-2`), medium effort as assigned.
- Worktree `/Users/mac02/dev/openbot`, branch `main`, HEAD / review base
  `2a208483183cabf58229d4edfda9fd271556113f`, artifact digest
  `15a3dffed3717056203712f948c3bbb219060e2ae28f7c2c783e0c3957c1d21a`
  (exclusion `plan/feedback-learning/phases/p05/docs`).
- All findings are from code inspection of the frozen artifact; I ran no tests in this round.

---

## `FBL-P05-B1-F1` — Skill-revision usage API skips the skill-view authorization

- **Classification:** actionable defect; severity Medium; category security/authorization.
- **Evidence:**
  - `src/adapters/persistence/learning/run_practices.rs:557-577` (`skill_revision_recent_use`):
    authorizes only company membership (`authorize_person_read_on`) and checks that the skill row
    exists in the company. It never checks that the viewer may view the skill.
  - `src/adapters/http/routes/learning/mod.rs:116-119` mounts
    `GET /api/companies/{company_id}/skills/{skill_id}/revisions/{revision_id}/usage`;
    `src/adapters/http/routes/learning/api.rs:399-413` calls the use case with no other check;
    `src/application/learning/mod.rs:526-536` forwards unchanged.
  - Every other skill read requires `managed_skill` (viewer manages the skill's unit):
    `src/application/use_cases/skill.rs:430-440, 513-538`. The UI caller
    (`src/adapters/http/routes/skill_library.rs:266-285`) is safe only because it calls
    `list_revisions`/`where_used` first.
  - Required: gated `TASK.md` section 2.3 ("For a skill revision: verify viewer can view the skill
    (`SkillUseCases::get_company` scope)") and gate finding `FBL-P05-G1-F4` ("authorize viewer
    access to the learning/skill first").
  - Observed: any company member can call the JSON route for a skill they cannot view and get
    `run_count` + `hidden_count` (total usage volume of that revision, and confirmation the
    skill/revision exists) plus which of their visible runs followed it.
  - Missing verification: the only test of `skill_revision_recent_use` uses the owner
    (`learning_fold_tests.rs:1903-1911`); there is no HTTP test of the route.
- **Fix direction:** enforce the skill-view rule inside the persistence/use-case function (one
  place for both callers), return NotFound otherwise, and add a test that a member who does not
  manage the skill's unit gets NotFound through the JSON route.
- **Instruction lesson:** `src/AGENTS.md` "One decision, one place" (same rule across entry points)
  was not applied to the second surface. Candidate: when a gated resolution names an authorization
  step, the acceptance mapping lists every route that reaches the reader, with a denied-viewer case
  for each. Observation, not hypothesis.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 recheck `FBL-P05-B1-R3`, digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52`: fixed. `run_practices.rs::skill_revision_recent_use` now requires management read on the skill's unit (denial → NotFound; other errors propagate), shared by the page and the JSON route. Decisive: `learning_fold_run_practices_…` denied-viewer case (PASS in `logs/FBL-P05-B1-R3-db-tests.txt`). The JSON route itself has no HTTP test; the check lives in the function both callers use.

## `FBL-P05-B1-F2` — Publish `practice_moves` and orphan move/retire bypass the learning clearance rule

- **Classification:** actionable defect; severity Medium; category security/authorization
  (originates partly in the gated decision: `TASK.md` section 4.2/4.3 is silent on clearance).
- **Evidence:**
  - Accepted p01 rule: `src/adapters/persistence/learning/writes.rs:39-47, 596-598, 641`
    (`require_clearance(level, existing.access_level, "edit" | "retire")`); adds also require
    clearance for the new row's level (`writes.rs:431-462`).
  - `src/adapters/persistence/learning/fold.rs:739-960` (`apply_publish_practice_moves_on`,
    `move_step_learnings_and_skills_on`), `fold.rs:1108-1215` (`move_orphan_step_practices`) and
    `fold.rs:1218-1334` (`retire_orphan_step_practices`) retire and supersede step learnings with
    no comparison of the actor's clearance to `learnings.access_level`. `apply_fold_on` does check
    it (`fold.rs:411-415`), so the omission is specific to these three paths.
  - Observed: a workflow manager whose clearance is below a step learning can retire it
    (`orphan_retired`) or supersede it; the replacement row keeps the higher `access_level` with
    that actor as `created_by` and `origin = 'manual'`, a state the manual add path refuses.
  - Impact: integrity of restricted learnings, not disclosure (text is not returned).
- **Fix direction:** load the actor's level in each path and refuse the whole operation (whole
  publish for `practice_moves`) when any affected learning is above it, owner excepted; share the
  p01 helper. Add a test with a lower-clearance workflow manager for publish Move, publish Retire,
  orphan move and orphan retire.
- **Instruction lesson:** a new writer of an existing guarded table should be checked against the
  existing writers' authorization predicates (`src/AGENTS.md` "Prove every by searching"). The gate
  did not list them either. Candidate: architecture-gate inventories for a new write path include
  "authorization predicates of existing writers of the same rows". Observation.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 recheck `FBL-P05-B1-R3`, digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52`: fixed. `fold.rs::require_clearance_for_all` (p01 `writes::require_clearance`) runs before any write on publish `practice_moves`, orphan move and orphan retire; orphan retire now locks step `layer_skills` then `learnings` (same order as the move paths, under the company lock) and retires by locked ids. Decisive: `learning_fold_publish_moves_validation_and_clearance` (PASS).

## `FBL-P05-B1-F3` — Unreviewed fold routing does not bind absorbed learnings or the target skill to the fold scope

- **Classification:** actionable defect; severity Medium-Low; category security (confused deputy).
- **Evidence:**
  - `src/adapters/persistence/workflow/learning_steps/apply.rs:700-866` (unreviewed branch):
    absorbed learnings are selected by `company_id AND id = ANY(...)` only; an existing target
    skill is selected by `company_id AND id` only. Only `fold.scope` is validated
    (`validate_fold_scope_ownership`, `apply.rs:1636-1675`). The skill's
    `current_instructions` are copied into `needs_review_folds`, and `raised_level` is raised from
    the unrelated learnings.
  - `src/adapters/persistence/workflow/learning_steps/review_view.rs:351-428` then shows the review
    reader the text of each absorbed learning (clearance-gated only) and the target revision's
    instructions, again by company-wide id.
  - The sibling `changes` path binds its target to the scope:
    `load_active_target_on(tx, company, target_id, &parsed.scope)` (`apply.rs:336`, `1799-1820`).
  - The scope/attachment/unit checks exist only at approval (`fold.rs:184-231, 384-404`), after the
    text has been displayed.
  - Observed vs required: IDs in a fold come from model output. A fold naming a learning of another
    department or any company skill (IDs obtained through prompt-injected signal text, say) puts
    that content in front of department D's reviewers. Skill instructions are unit-scoped
    everywhere else (`managed_skill`). Exploitation needs valid UUIDs, hence Medium-Low.
  - Missing verification: no test offers a fold whose absorbs or target lie outside the fold scope
    in unreviewed mode.
- **Fix direction:** in the unreviewed branch refuse a fold unless every absorbed learning is active
  and in `fold.scope`, and an existing target is attached to that scope and editable (same
  predicate as gather's `fold_skills`); make the review-view lookups scope-bound too. Add the
  out-of-scope cases to the fold tests.
- **Instruction lesson:** `src/AGENTS.md` "Claims need proof; labels need enforcement" — a declared
  scope was not checked against the rows it names. Cause otherwise unknown.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 recheck `FBL-P05-B1-R3`, digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52`: fixed. Unreviewed branch refuses `learning.fold_out_of_scope` via `learning_steps::{learnings_in_scope_on, fold_target_in_scope_on}` before the ceiling/level and text handling; review view binds absorbed-text and current-instructions lookups to the fold scope and skill. Decisive: `learning_fold_unreviewed_fold_out_of_scope_is_refused_before_review` (PASS).

## `FBL-P05-B1-F4` — Batch A evidence does not establish cascade, exactness, or the `proof_on` ambiguity path

- **Classification:** actionable defect; severity Medium; category verification (mapping mismatch).
- **Evidence:** `TASK.md` section 6.2 row "`run_practices` matches prepared document (Tools +
  ModelOnly), cascades; … | `prepare_agent` / `prepare_on` / `proof_on`" is marked PASS on
  `learning_fold_run_practices_matches_prepared_and_recent_use_scoping`. In
  `src/adapters/persistence/workflow/learning_fold_tests.rs`:
  1. **Cascade (1917-1941):** the delete of `priv_run`'s executions runs under
     `SET LOCAL session_replication_role = replica`, which disables foreign-key triggers including
     `ON DELETE CASCADE`. The only assertion afterwards counts rows of the *other* run
     (`remaining_pub >= 4`). Nothing shows a `run_practices` row being removed, and the delete
     leaves `priv_run`'s rows orphaned in the shared test database. The comment "Direct FK cascade
     test on a non-replica transaction" describes a test that is not there.
  2. **Exactness (1786-1823):** assertions are `rows.iter().any(...)` presence checks plus one
     absence check. No comparison of the `run_practices` set with the frozen document
     (`agent_history_exchanges.frozen_preparation` / `task_harness_runs.workflow_prepared`), so an
     extra or mis-layered row passes. Plan 05 focused check: "`run_practices` matches the prepared
     document".
  3. **`proof_on` (gate `FBL-P05-G1-F2`, `N5`):** `run_practices_match_on` is reached only from
     `preparation.rs:231` on `Attempt::Ambiguous`. No test drives that path with practices present
     (`grep` for ambiguity/commit-ack injection in the fold tests is empty), so the mismatch →
     `Evidence::NotApplied` → rewrite behaviour is unexercised. Root `AGENTS.md`: a defect fix is
     proven by replaying the reported scenario through the production entry point.
  - The DDL (`migrations/20260817000000_init_schema.sql:24403-24408`) and the code read correctly;
    this finding is about evidence, not a demonstrated behavioural defect.
- **Fix direction:** (1) delete an execution or run without replica mode and assert its
  `run_practices` rows are gone; (2) assert set equality between `run_practices` and the frozen
  document's practice ids/skill revision ids/layers for both steps; (3) add an ambiguity test with
  the existing lost-commit-ack harness (`agent_history_commit_ack_tests.rs`) for a ModelOnly step:
  rolled-back prepare with non-empty practices, and committed set S1 followed by a learning change,
  each ending with `run_practices` equal to what the step ran with. If (3) cannot be built, record
  it as NOT EXERCISED with the reason rather than PASS.
- **Instruction lesson:** verification-contracts already says a test's name or green result does
  not establish the relation; the author's mapping named `proof_on` without a case that reaches it.
  Candidate: each mapping row names the line/branch its assertion distinguishes. Observation.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 recheck `FBL-P05-B1-R3`, digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52`: fixed for (1) cascade through production `retire_tree`, (2) exact per-step sets, (3a) rolled-back ModelOnly lost-ack → `resolved_not_applied`, zero rows, retry writes the exact set, and the committed lost-ack case. (3b) committed set followed by a learning change before resolution stays NOT EXERCISED with a stated harness reason; accepted as a recorded gap (the branch is the same set comparison 3a exercises).

## `FBL-P05-B1-F5` — Gated or security-relevant cases dropped from the tests without disposition

- **Classification:** actionable defect; severity Low-Medium; category verification.
- **Evidence:**
  1. Gated `TASK.md` section 5 item 7 promises a "converging moves cap check" for
     `learning_fold_publish_moves_…`; the test header (line 8) repeats it, but the body has no
     converging-move, cap, duplicate `from_step`, or from/to-overlap case (`grep -i
     'converg\|CAP_REACHED\|overlap'` finds only the header and the manual-add cap test). The
     validation at `fold.rs:764-817, 889-960` is unexercised. Section 6 records no disposition.
  2. Open draft (Batch E, `FBL-P05-G1-F4` item 3): `learning_fold_tests.rs:2177-2212` tests only
     the href gating in the review view. The editor-side gate
     (`routes/workflows/ui/authoring/library.rs:262-322`: decision read access,
     `payload_restricted`, `note.workflow_id == workflow`) has no test, though
     `structural_note_text` is a pure function.
  3. Recent-use for skill revisions is asserted for the owner only (see `FBL-P05-B1-F1`).
  - The recorded association-only gap (TASK 6.4) is acknowledged and stays a gap; it is not part
    of this finding.
- **Fix direction:** add the converging-cap and overlap/duplicate cases, unit tests for
  `structural_note_text` (restricted payload, other workflow, plain-string note, out-of-range
  index) plus one denied-decision case through `load_structural_note`, or record an explicit
  agreed disposition for each.
- **Instruction lesson:** skill rule "Replacing, narrowing or dropping a gated or mapped case needs
  B's agreement before freeze" was not followed for item 1. No new instruction needed.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 recheck `FBL-P05-B1-R3`, digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52`: fixed. Duplicate, overlap and converging-cap publish cases added; `structural_note_text` unit-tested. Denied decision through the full `load_structural_note` route stays NOT EXERCISED (three-arm match); accepted as a recorded gap.

## `FBL-P05-B1-F6` — Recent-use readers are unbounded and authorize one run at a time

- **Classification:** actionable defect; severity Low-Medium; category performance/bounds
  (originates in the gated decision: `FBL-P05-G1-F4` required counts over all runs).
- **Evidence:** `src/adapters/persistence/learning/run_practices.rs:517-548` and `592-660` load
  every run that ever followed the learning / any listed revision, and
  `filter_recent_runs_on` (`408-436`) issues `authorize_association_read` per run. The skill page
  does this for every revision on each render (`routes/skill_library.rs:266-285`). A department
  rule or skill is followed by every `agent.run` on that department's desks, so work per page view
  grows with retained runs. `src/AGENTS.md`: "Hot paths do not scan whole tables";
  `src/adapters/persistence/AGENTS.md`: "Replace per-parent query loops with bounded batch reads.
  Operational views must cap their working set and visibly report truncation".
- **Fix direction:** keep exact semantics but bound the work: memoize the association decision per
  distinct `(channel_id, principal_id, thread_id)`, and cap the candidate set (for example the
  newest N runs) with a visible "N+" when truncated; or express the visibility predicate in SQL.
  Say in TASK which bound was chosen.
- **Instruction lesson:** the gate fixed a correctness leak by removing a bound and did not name the
  replacement bound. Candidate: a gate resolution that removes a `LIMIT` states the new bound.
  Observation.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 recheck `FBL-P05-B1-R3`, digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52`: fixed. Newest 200 distinct runs per learning / per revision in SQL (fetch 201 to detect), `truncated` → "N+" on the page, association decision memoized per `(channel, principal, thread)`. Counts are exact up to the cap and marked beyond it. The truncation branch (>200 runs) is NOT EXERCISED; accepted as a recorded gap.

## `FBL-P05-B1-F7` — Review view computes `idle` differently from gather

- **Classification:** actionable defect; severity Low; category correctness/consistency.
- **Evidence:** gather: `idle = older than 90 days AND the learning's scope had no runs`
  (`learning_steps/gather.rs:541-632`, matching plan 05 C2). Review view:
  `older than 90 days AND no run_practices row for the learning`
  (`learning_steps/review_view.rs:495-513`). The two disagree for, e.g., a department rule in a
  department whose runs never rendered it (rooms, model-only steps, above the run's ceiling):
  the reviewer sees an "Idle" badge for a learning the analyst was not told is idle. Plan 05 C3
  wants the reviewer to see the same evidence. `src/AGENTS.md` "One decision, one place".
- **Fix direction:** share one idle predicate between gather and the review view.
- **Instruction lesson:** cause unknown; no change proposed.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 recheck `FBL-P05-B1-R3`, digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52`: fixed. `gather::{is_idle, learnings_with_scope_runs_on}` used by gather and the review view; the single query keeps the previous per-scope semantics (department desks, desk, step executions; pass runs excluded). Decisive: discriminating case in `learning_fold_effectiveness_…` (PASS).

## `FBL-P05-B1-S1` — Optional suggestions (not acceptance-blocking)

- **Classification:** optional suggestions; category maintainability/UX.
- **Evidence and suggestions:**
  1. `routes/workflows/ui/authoring/editor.rs:56-74`: `workflow_overview(..)` and
     `list_workflow_layer_skills(..)` errors become empty lists, so a failed read shows "nothing
     disappears" on the publish view. Prefer propagating or showing that the list is unavailable.
  2. `pages/workflow_authoring/preview.rs:303-309`: "Removed label(s): … (N example(s) affected)"
     prints the step's total example count, not the affected count.
  3. `learning_steps/apply.rs:686-696`: the refusal code is derived with `msg.contains(..)` on the
     error text, and any other error (including Forbidden) becomes `learning.fold_refused`;
     a typed error from `apply_fold_on` would be sturdier.
  4. `application/workflow/authoring/practice_moves.rs:149`: 4-tuple accumulator
     (`src/AGENTS.md` "Name your tuples"); `apply_fold_on` (`fold.rs:90-569`) is ~480 lines with
     nine positional parameters under `#[allow(clippy::too_many_arguments)]`.
  5. `practice_moves` length is not bounded at the publish boundary (only by the request body
     limit) and is persisted as given.
  6. `move_orphan_step_practices` does not require `from_step` to be orphaned; a manager can move a
     live step's practices through the "orphans" route.
  7. A step-scope fold into a *new* skill is owned by the workflow's managing department or the
     root (`fold.rs:300-313`); a department reviewer who does not manage that unit can never
     approve it, and gather does not steer the analyst away from proposing it.
- **Resolution history:** 2026-12-15 recorded; no action required for acceptance.
  - 2026-12-15 recheck `FBL-P05-B1-R3`: not taken by the author this round; remains optional.
