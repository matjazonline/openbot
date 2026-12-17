# Phase `p05` reviewer notes (Reviewer B)

## `FBL-P05-B1-R2` — batch review of `FBL-P05-B1` (whole phase `p05`)

### Identity

- Date 2026-12-15; workflow `implement-opus-reviewed-2_4`; stage: batch review (first code review
  of this batch; `FBL-P05-B1-R1` in logs is a failed author run only).
- Reviewer: Fable 5.2 (`claude-fable-5-2`), medium effort as assigned; fresh subagent, no Agent
  tool used.
- Phase `p05`; worktree `/Users/mac02/dev/openbot`; branch `main`; phase start = review base = HEAD
  `2a208483183cabf58229d4edfda9fd271556113f` plus accepted p01–p04 working tree.
- Artifact digest `15a3dffed3717056203712f948c3bbb219060e2ae28f7c2c783e0c3957c1d21a`, exclusion
  `plan/feedback-learning/phases/p05/docs`. Confirmed at start and again before returning.
- Gated decisions: `FBL-P05-B1-G1` PASS at `TASK.md` Rev 2 (`FBL-P05-G1-F1`..`F7`, `N1`..`N7`).
- Records: `TASK.md`, `REVIEW.md`, findings `agent-review-findings.md`.
- Coordination: `plan/feedback-learning/COORDINATION.md` revision 5; plan-wide `FBL-I001`–`I003` r1;
  notices `FBL-N001`–`N005`. Immutable copy `logs/FBL-P05-B1-R2-coord-r5.md` is byte-identical
  (checked at start and before returning). No notice changes p05's requirements.
- Evidence manifest `logs/FBL-P05-B1-R2.evidence.json`: checker passes for the digest
  (7 PASS, 2 FAIL retained, 2 NOT EXERCISED).

### Coverage and evidence

Requirements were taken from `05-folding-and-effectiveness.md` (Batches A–E, focused checks,
acceptance), root/`src`/persistence `AGENTS.md`, and the gate record. Everything below is
**inspection**; I executed no tests and created no database (author's retained run inspected:
`logs/FBL-P05-B1-R2-db-tests.txt`, 185 passed, all seven `learning_fold_*` present).

Read in full or in the relevant parts:

- Schema: `learnings.folded_into`, state check, `guard_learning_insert`,
  `guard_learning_immutability`, `learnings_folded_into_fk`, `run_practices` DDL and indexes,
  `skill_revisions_company_id_id_key`, `workflow_versions.practice_moves`.
- `learning/fold.rs` (all), `learning/run_practices.rs` (all), `agent_history/frozen.rs` write
  point, `agent_history/preparation.rs` `prepare_on`/`proof_on`/label derivation,
  `learning/practices.rs` label filter, `skill/layer_skills.rs` dedup, `agent_skills.rs` mode.
- `learning_steps/apply.rs` fold branch and helpers, `gather.rs` scope discovery / empty state /
  effectiveness / `fold_skills`, `review_view.rs` notes / effectiveness / folds.
- Publish path: `workflow/definitions.rs` `publish_on`/`insert_version`,
  `lifecycle/contracts.rs`, `routes/workflows/definitions.rs`, `authoring/practice_moves.rs`,
  UI `authoring/editor.rs`, `preview.rs` disappearing list, `authoring/library.rs` note loading.
- Routes: `routes/learning/mod.rs`, usage handlers in `api.rs`, `application/learning/mod.rs`
  fold/orphan/usage use cases, `routes/skill_library.rs` usage call, `use_cases/skill.rs`
  view rules, `learning/writes.rs` clearance rules.
- Template `learning-review.yaml` fold schemas, `check` routing, `review` proposal, `apply_review`.
- Tests: outline of `learning_fold_tests.rs`; full read of the retire race and the
  `run_practices`/recent-use test; assertion summaries of the main fold and publish tests.

Gated resolutions checked against code:

- F1 honoured (column-scoped `SET NULL`, trigger carve-out, step-key supersede).
- F2/N5 honoured in code (unconditional set match in `proof_on`), **not exercised** (`F4`).
- F3 honoured (skills locked first, unit-manager check, read-ceiling and `raised_level`,
  workflows collected from folds, savepoint per fold); a gap the gate did not cover is `F3`.
- F4/N6: learning recent use honoured; skill-revision API misses the skill-view check (`F1`);
  Open draft href and editor gating honoured by inspection, editor side untested (`F5`).
- F5 honoured (column, canonical compare, hash input unchanged when empty).
- F6/N7 honoured (shared extractor incl. `properties.label.enum`, label-only retire, overlap
  rejection, cumulative caps) — cap/overlap cases untested (`F5`).
- F7 honoured by inspection of the template; registry/doc text only skimmed.
- N1 honoured: mode derivation equals `PreparedSkills::from_collected`; one revision per skill per
  execution because layer skills are deduplicated by `skill_id`, so the unique index is safe.

Assumptions challenged: same-revision-on-two-layers vs the unique index (safe); one exchange per
execution for the withheld-skills scalar subquery (holds per existing tests); company-lock
serialization of fold, publish moves, manual writes (holds via `management::begin` /
`lease::lock_fence`); clearance on the new write paths (does not hold: `F2`).

Session-2 test rewrites judged against the originals:

- Reject payload `{"items": [], "folds": []}`: required by gated F7. Justified.
- `decision.agent` example `billing` now withheld, positive `approve` case added: follows 05 D3 and
  gated F6. Justified, not weaker.
- Classifier gets step practices only: plan 01 line 92 / 04 item 7. Justified.
- Department cap 12 → 9 rules for 75 %: matches `limits.rs`. Justified.
- Decision submit carries only `data_schema` fields: matches the UI form. Justified.
- Recent-use viewer changed to an Ops lead with clearance hiding: justified; association-only
  hiding remains the recorded gap.
- The three production fixes for collapsed authorization errors read correctly.

Reviewed only lightly (do not read this round as uniform coverage): `pages/learning.rs`,
`pages/layer_skills.rs`, `pages/company_skills.rs`, `pages/workflow_decision*` and
`routes/workflows/decisions.rs` form parsing, `registry/learning.rs` contracts and
`docs/workflow-language-v1.md`, manual fold UI handlers in `routes/learning/ui.rs`, gather's desk
branch of `fold_skills`, bodies of tests 4 and 6, `.sqlx/`, CSS class audit. Not exercised by
anyone: Playwright protocols (`FBL-N002`), association-only recent-use hiding.

### Outcome

**Changes required.** Findings (`agent-review-findings.md`):

- Actionable: `FBL-P05-B1-F1` (Medium), `F2` (Medium), `F3` (Medium-Low), `F4` (Medium,
  verification), `F5` (Low-Medium, verification), `F6` (Low-Medium), `F7` (Low).
- Optional: `FBL-P05-B1-S1`.

Unresolved questions: none that block correction. A recheck should cover the correction delta by
finding ID plus the affected fold/publish/recent-use tests.

### Process and instruction feedback

- Batch size: too large for one medium-effort pass to cover uniformly (about 60 files with p01–p04
  mixed into the same uncommitted diff and no per-phase baseline to diff against). The file list
  helped; a saved p04 snapshot or patch would have let the reviewer see the p05 delta exactly.
- Gate: useful (seven real defects fixed before code). It missed clearance on the new learning
  writers (`F2`) and removed a bound without naming a replacement (`F6`) — defects in the gated
  decision. `F1`, `F3`, `F4`, `F5`, `F7` are implementation or evidence errors.
- Author records: section 6.4 was candid about test rewrites and the association gap, which made
  the rewrite check quick. The 6.2 mapping overstated two rows (`cascades`, `proof_on`).
- Candidate instructions (not adopted here): (1) a mapping row names the branch its assertion
  distinguishes; (2) gate inventories for a new write path list the authorization predicates of
  existing writers of the same rows; (3) a gate fix that removes a `LIMIT` names the new bound.
  Evidence: `F4`, `F2`, `F6`.

## `FBL-P05-B1-R3` — correction recheck of `FBL-P05-B1-F1`..`F7`

### Identity

- Date 2026-12-15; workflow `implement-opus-reviewed-2_4`; stage: correction recheck by finding ID;
  reviewer Fable 5.2 (`claude-fable-5-2`), same reviewer as `FBL-P05-B1-R2`.
- Worktree `/Users/mac02/dev/openbot`, `main`, HEAD/base `2a208483183cabf58229d4edfda9fd271556113f`,
  digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52` (same exclusion),
  confirmed before and after the recheck.
- Coordination rev 5, identical to `logs/FBL-P05-B1-R3-coord-r5.md`; notices unchanged.
- Evidence `logs/FBL-P05-B1-R3.evidence.json` validates for the digest (8 PASS, 1 FAIL retained,
  3 NOT EXERCISED). Author dispositions: `TASK.md` section 7.

### Coverage and evidence

Inspection of the correction delta only; I ran no tests. Author's run inspected:
`logs/FBL-P05-B1-R3-db-tests.txt` (190 passed, 0 failed; the two new fold tests, the two
`learning_model_only_lost_ack_*` tests and the `structural_note_text` unit test are present and ok).

- F1/F6: read `run_practices.rs` recent-use readers in full (auth, SQL rewrite, memo, truncation).
- F2: read `require_clearance_for_all`, its three call sites, and the restructured orphan retire.
- F3: read both helpers in `learning_steps/mod.rs`, the unreviewed branch order in `apply.rs`, and
  the review-view lookups.
- F7: read `is_idle` and `learnings_with_scope_runs_on` and compared with the R2 queries.
- F4/F5: checked the new assertions by name and decisive line (exact `BTreeSet` comparison,
  `retire_tree`, `resolved_not_applied`/`resolved_applied`, duplicate/overlap/converging cases).

New-defect checks requested: orphan-retire lock order now matches the move paths and still runs
under the company lock — no inversion found; F6 SQL returns the newest distinct runs per
learning/revision and counts are exact below the cap; F7 query is semantically the same as the three
it replaced. No new finding.

Not exercised and accepted as recorded gaps: F4(3b), recent-use truncation above 200 runs, denied
decision through the `load_structural_note` route, association-only hiding, Playwright
(`FBL-N002`). Areas named as lightly reviewed in `FBL-P05-B1-R2` were not revisited.

### Outcome

**PASS** for digest `4cbe3e174c47c15e38c6968ab392ee5b3b8faae5999689f62c80cb7d07cd7f52`.
`FBL-P05-B1-F1`..`F7` fixed (resolution history updated); `FBL-P05-B1-S1` remains optional.

### Process and instruction feedback

- The per-finding table with a decisive test and explicit NOT EXERCISED reasons made the recheck
  fast; no instruction change supported beyond the candidates in `FBL-P05-B1-R2`.
