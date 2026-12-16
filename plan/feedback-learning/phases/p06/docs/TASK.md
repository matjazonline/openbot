# Phase `p06` — Integration, documentation and release

- **Plan / phase:** `plan/feedback-learning`, `06-integration-and-release.md`, phase ID `p06`.
- **Workflow:** `implement-opus-reviewed-2_4` (Claude Code root session
  `0c991ea6-e25d-4972-8020-3f51d09f26b0`). Root = A (Opus 5.5, effort unverified/proxy-managed,
  user-confirmed 2026-12-15). B: Fable/medium `general-purpose` subagent, spawned fresh for p06.
- **Record root:** `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p06/docs/`.
- **Worktree / branch:** `/Users/mac02/dev/openbot`, `main` (uncommitted p01–p06 work).
- **Base:** `origin/main` `9e03e67a` (brought in 2026-12-15 over p01–p05's base `2a208483`; see
  coordination `FBL-N007`). Prerequisites: p01–p05 accepted (digests in `COORDINATION.md`).
- **User instruction (2026-12-15):** "continue and push to main when complete" — commit and push
  after p06 is accepted.
- **Coordination:** rev 7, notices `FBL-N001`–`FBL-N007` read; `FBL-N002` superseded for p06
  (`npm ci` installed `node_modules`).

## 1. Requirements (06-integration-and-release.md)

1. Ten database-backed journeys, prefix `learning_e2e_`, scripted model and effects.
2. Browser protocols: Learning section (modes, add, retire, status); desk settings; decision page
   teach fieldset and review view; skills page history, diff, restore; publish view with orphaned
   practices. `./scripts/check-css.sh`.
3. Docs: new `docs/learning.md`; `docs/departments.md`; `docs/workflow-language-v1.md`;
   `docs/agent-authoring.md`; `docs/workflow-operations.md`. Name only enforced configuration.
4. Release gate once: `./scripts/check.sh`, `./scripts/stack-budget.sh`, `./scripts/check-css.sh`,
   browser protocols; record every command, result and executed-test count; name checks that
   could not run.

## 2. Merge of `origin/main` (pre-step)

`git checkout -m --detach origin/main`, then `git reset -q`, `git branch -f main HEAD`,
`git symbolic-ref HEAD refs/heads/main` (backup: scratchpad `backup/tracked.patch`,
`backup/untracked.tgz`). 16 conflicted files; resolutions:

| File | Resolution |
| --- | --- |
| init migration (`agent_binding_target_shape`, `agent_binding_reserved_alias`) | union: `read_run_diagnostics`, `propose_learning` (+ reserved `read_skill`) |
| `agent.rs`, `agent_contract.rs`, `agent_context.rs`, `publication/types.rs`, `authority.rs`, `resources.rs`, `workflow_agent/mod.rs`, `agent_publication/tools.rs`, `agent_authoring/catalog.rs`, `sample/tools.rs`, `preview.rs`, `infra/workflow.rs`, `workflow_tool_support.rs` | union of main's `RunDiagnostics` arms and ours (`ProposeLearning`, `ReadSkill`, `Learning`) |
| `recovery.rs` (authored `final_error` → `$end`) | both effects: main's `run_failure_note::file_on` (boxed) **and** our `capture_run_failure_on` |
| `exactness_tests.rs` | union; target count 17 ("Eleven single-sample variants") |
| post-merge compile fixes | `RunDiagnosticsToolCall { origin }` uses the unwrapped `origin` (our `PreparedTool.origin` is `Option`); main's new `chat_approval_card_tests.rs` `SubmitDecision` gains `teach: None` |

## 3. Implementation

- **Journeys** `src/adapters/persistence/workflow/learning_e2e_tests.rs` (registered in
  `message_tests.rs`), reusing p05's `FoldFixture` (made `pub(super)`, no behaviour change).
- **Browser:** `scripts/tests/learning-browser.mjs` (Learning section, desk page, publish view);
  producers `dump_learning_browser_fixtures` (`routes/learning_tests.rs`, real router) and
  `dump_learning_publish_browser_fixtures` (`workflows/ui/authoring/tests.rs`, real validate);
  `scripts/tests/skill-bundle-browser.mjs` gains history/compare/restore with new outputs from
  `dump_skill_bundle_browser_fixtures`. Existing teach/review protocol in
  `scripts/tests/workflow-decisions.mjs` (written in p02/p03, first executed now). Wired into
  `scripts/check.sh`, `scripts/check-support.sh`, `.github/workflows/ci.yml`.
- **CSS:** `assets/app.css` regenerated (stale on main: `checkbox-xs`, `m-0`, `m-1`, `m-2`, `ml-5`
  from main's pages; none from this plan).
- **Docs:** as listed in 1.3.
- **Transport boundary fix (found by the gate once a real `rg` was on PATH):** p03's
  `impl From<sqlx::Error> for LearningStepError` lived in `src/application/workflow/learning_steps.rs`
  (application importing `sqlx`). Moved unchanged to the adapter
  `src/adapters/persistence/workflow/learning_steps/mod.rs` (same crate, so no call-site change).
  Earlier phases' gate runs passed silently without `rg` (repo learning `l-a06a4e9c`).

## 4. Verification mapping

| Requirement | Test / check | Decisive assertion |
| --- | --- | --- |
| J1 auto, members-only desk | `learning_e2e_auto_desk_learning_from_teach_reaches_only_its_desk` | real `decision.human` reject + `TeachMark{Desk}` → `teach` signal; provisioned pass (scripted analyst) ends `succeeded` without review; learning `origin=automatic, scope=desk`; next run's model request contains the rule and `run_practices(draft) == {(L, -, desk)}`; sibling desk run: request lacks it, no rows |
| J2 outsider rule / public desk | `learning_e2e_public_desk_feedback_is_reviewed_and_edited_text_applied` | dept `auto`, public desk → `apply_auto.applied == 0`, pass parks; reviewer edits text → only edited text exists, `origin=reviewed, scope=desk`; proposed text never written |
| J3 classifier correction | `learning_e2e_classifier_correction_reaches_classify_not_agent_run` | `TeachMark{Step route, billing}` → reviewed `example` (label `billing`); classify request contains it, `agent.run` request does not; `run_practices(route) == {(L,-,step)}`, `draft` empty |
| J4 agent suggestion | `learning_e2e_agent_suggestion_is_proposed_reviewed_and_followed` | published agent with `propose_learning` binding calls the tool → `suggestion` signal, author `agent`, `external=false`; reviewed pass applies; next run request contains it; exact `run_practices` |
| J5 inheritance and order | `learning_e2e_inherited_learnings_reach_a_nested_desk_in_order` | root → parent → dept → desk → step texts appear in that order in the request; `run_practices` exact with layers department×3, desk, step |
| J6 levels | `learning_e2e_level_six_learning_respects_the_run_level` | L6 dept rule absent from a manual run started by a level-0 lead (no rows, `content_level 0`); present for owner's run with exact row and `content_level 6` |
| J7 fold | `learning_e2e_fold_replaces_absorbed_learnings_with_a_desk_skill` | desk at 75% of cap, zero signals → analyst called once; approved fold → new skill attached to the desk (`layer_skills.layer = desk`), absorbed 3 retired `folded` into the revision; next run request lacks their texts and lists the skill; `run_practices` holds the revision, not the absorbed ids, and `near_cap-3+1` rows |
| J8 skill restore | `learning_e2e_restored_skill_reaches_next_run_and_resumed_run_keeps_its_text` | run prepares (frozen) with rev 2, lease released; restore rev 1 → new revision; resumed run's request has rev 2 text only and its `run_practices` names rev 2; next run has rev 1 text and names the restored revision |
| J9 renamed step | `learning_e2e_renamed_step_moves_its_learnings` | publish v2 with `PracticeMove::move_to(draft, compose)`: exactly one active learning on `compose`, none active on `draft`; v2 run's request contains it, `run_practices(compose)` names the moved row |
| J10 quiet pass | `learning_e2e_quiet_pass_makes_no_model_calls` | scripted model with zero turns finishes 0; gather `state = empty` |
| Learning section | `learning-browser.mjs` test 1 (fixtures from the real router) | outsider copy and status line visible; every field labelled; mode needs a reason (no post), posts `{mode, reason, expected_revision}`; add posts `{text, access_level}` and swaps; retire posts `/retire` and moves to retired history |
| Desk settings | `learning-browser.mjs` test 2 | public desk options `['', off, review]` (no auto); members desk includes `auto`, posts mode/reason, swaps card |
| Decision teach fieldset + review view | `workflow-decisions.mjs` (p02/p03, first executed in p06) | teach fields posted; review view outsider badge / restricted source; approve disabled while invalid |
| Skills history, diff, restore | `skill-bundle-browser.mjs` test 2 | `Revision history (2)`, one restore button, compare GET carries selected `from/to`, restore POST carries `expected_revision_id = current`, swapped section `Revision history (3)` with "Restored from Rev #1" |
| Publish view orphans | `learning-browser.mjs` test 3 (real validate through the authoring router) | removed step listed with `1 rule(s)…step removed`, options `['', move:compose, retire]`, publish POST carries `practice_move:<step>=move:compose` |
| CSS | `bash scripts/check-css.sh` | regenerated bundle identical |
| Docs | read against code; `check-integration-docs.py` | values cited (caps, intervals, codes, limits) taken from `limits.rs`, `learning/mod.rs`, `learning_tools.rs`, template |

**Stand-ins / not proved here:** browser specs answer POSTs with canned router responses (no live
server); J1–J10 call the pass by admitting the provisioned binding (`admit_pass`) instead of the
schedule tick (the schedule path is covered by p03's `learning_pass_interval_…` test); J8's resume
calls `prepare_agent` + `release_io` before the worker re-claims (no crash injection).

Further stand-ins (`FBL-P06-B1-F3`):

- J4's agent receives a literal step context, not an internal thread with a member message; the
  thread → agent path is p02's (`learning_tools` tests).
- J6 adds the level-6 learning by hand (`add_manual`), not from level-6 work; level capture from
  work is p02/p03's (`learning_signal_*`, `learning_pass_level_ceiling_*`).
- The publish spec answers the publish POST with a literal (the request it inspects is real); the
  skill history/diff/restore fixtures render the real fragments from hand-built revisions, not
  through the router; the decision review fixture has no fold item, so fold cards have no browser
  coverage (Rust: `learning_fold_*` review-view tests).

`FBL-N006` NOT EXERCISED candidates — disposition: not exercised in p06, left as recorded gaps
(no product change depends on them in this phase):

| Candidate | Reason / nearest evidence |
| --- | --- |
| association-only recent-use hiding | needs a run linked to the scope only by an association row; `learning_fold_run_practices_matches_prepared_and_recent_use_scoping` covers clearance/channel/admin scoping |
| recent-use truncation above `MAX_RECENT_USE_CANDIDATE_RUNS = 200` | needs >200 candidate runs; `run_practices.rs` reads `cap + 1` rows and sets `truncated` (by inspection) |
| committed-then-changed ModelOnly preparation (F4(3b) interleaving) | needs a hook between preparation commit and a practice change; J8 covers the resumed-run freeze sequentially |
| denied decision through the full Open draft route | `learning_fold_effectiveness_counts_idle_and_review_view` covers the viewer-gated Open draft notes on `LearningReviewView`; the route-level denial is not driven |

## 6. Corrections (round `FBL-P06-B1-R2`)

| Finding | Change |
| --- | --- |
| F1 | `docs/workflow-language-v1.md:4` → 30 step types |
| F2 | `docs/learning.md`, `docs/departments.md`: `run_as` is the manager who last turned learning on, changed a learning mode while it stayed on, or changed the pass settings (`pass.rs` `reconcile_department_pass_on` re-points `run_as` from `set_department_mode`, `set_desk_mode`, `configure_pass`) |
| F3 | stand-ins and N006 dispositions above |
| F4 | `learning.gather`: the traffic-scaled reads (30-day `run_practices` counts, scope-had-runs `EXISTS` scans) move before `lock_fence` (`prefetch_effectiveness_on`, a superset: department/desk learnings of D and step learnings of a pending signal's step or of a workflow bound on D's desks, any level). Under the fence only learnings missing from the prefetch (created in between) are read. `signals_after` stays under the fence (bounded by the claimed signals, ≤ `MAX_GATHER_SIGNALS`). Everything else under the fence is bounded by caps or the signal claim. `learning.apply` reads only the pass run's decision and cap counts (bounded by the cap constants) — no traffic-scaled read, so no change. Test: `learning_fold_effectiveness_counts_idle_and_review_view` asserts every reported learning is in the prefetch set |
| S1 | desk "Learning card in the desk's settings"; root department pass desk fallback documented. Restore-assertion tweak not taken (the compare form's default is the current revision in the fixture; asserted value unchanged) |


## 5. Check results (round `FBL-P06-B1-R1`)

| Check | Result | Log |
| --- | --- | --- |
| Merge: fresh migrate + `sqlx prepare --check`; focused DB set incl. main's run-diagnostics/exactness/chat-approval-card/recovery | PASS, 345/345 | `FBL-P06-merge-prepare.txt`, `FBL-P06-merge-focused-tests.txt` |
| Journeys `learning_e2e_` | attempts 1 (7/10), 2 (9/10), 3 PASS 10/10 — failures were fixture errors (reserved slug `quiet`; worker's app domain for direct `prepare_agent`; a manual run's ceiling is its starter's, so the level-0 run is started by the level-0 lead) | `FBL-P06-B1-R1-e2e-attempt{1,2,3}.txt` |
| fmt + `git diff HEAD --check`, clippy `-D warnings`, `source_modules` (8), runner coverage, workflow-sample/integration boundary, integration docs, transport boundary (+ fixture test, real `rg`), check-css | PASS (transport boundary FAIL on attempt 1 → fixed, §3) | `FBL-P06-B1-R1-*.txt`, `FBL-P06-B1-R1-transport-boundary-attempt1.txt` |
| Focused DB set (p05 filters + `learning_e2e_` + main's areas) | 332 passed, 23 failed with `53300 too many clients` (server `max_connections=100` shared with other sessions' `open_bots_own_*` databases); rerun of the affected groups PASS 44/44 | `FBL-P06-B1-R1-db-tests.txt`, `FBL-P06-B1-R1-db-rerun.txt` |
| Browser: producers (3 ignored + 2 decision) and `learning-browser.mjs` (3), `skill-bundle-browser.mjs` (2), `workflow-decisions.mjs` (1) | PASS (attempts: locator fixes; one swap race fixed by waiting for "Learning mode saved." — then 5/5 repeat runs) | `FBL-P06-B1-R1-browser-final.txt`, `-browser-attempt{1,2,3}.txt` |
| Release gate (`check.sh`, incl. stack budget) | run on R4 digest `b38f9dad…`; triage and one correction in §9 | `FBL-P06-R5-*.txt` |

## 7. Release-gate triage (round `FBL-P06-B1-R3`)

`./scripts/check.sh` on digest `5f5eb0f3…` (log `logs/FBL-P06-B1-R2-check-sh-partial.txt`, DB suite
`logs/FBL-P06-B1-R2-check-sh-dbsuite.txt`): DB suite 6099 passed, 36 failed, 41 ignored (8486 s);
browser protocols 54 passed, 2 failed; stopped at Stack budget after corrections changed the tree.
Machine load 14–22 throughout (another session's `check.sh` on the same Postgres). Each failure
(`logs/FBL-P06-R3-failed36.txt`) classified by rerun on a fresh DB and, where unclear, against
untouched `origin/main` `9e03e67a` in a separate worktree (scratchpad `mainbase`):

| Failure(s) | Cause | Disposition |
| --- | --- | --- |
| `department_context_follows_the_instructions_and_precedes_skills` | p04 inline skills name their layer (`Skill pricing (agent):`) | expectation updated |
| `autonomous_agent_authoring_catalog_builtin_choices_do_not_offer_builder_or_slots` | p02 offers the `propose_learning` builtin | expectation updated |
| `workflow_harness_*` (4), `jsonb_row_context_checkpoint_*` | p05 checks the prepared version, tools and inline skills for model-only records; the fixture's hand-built preparation had none | fixture now a valid model-only preparation (`PREPARED_AGENT_VERSION`, `tools: []`, `PreparedSkills::empty()`); the check is unchanged |
| `doop_agent_published_editor_approvals_and_worker_restart_reuse_one_canvas` | the three Doop guides (~30 KB) exceed `INLINE_SKILL_BYTES`, so p04 lists them and offers `read_skill` (plan 04 Batch C.3) | test asserts the listing, `read_skill` in the tools and no inlined text; `integrations/doop/README.md` and `docs/doop-documents.md` state it |
| `html-injection-browser.mjs` "form feedback…" | unanswered lazy requests: `/chat-mirror` (main, pre-existing) and `/learning` (ours) | spec answers `/learning`; `/chat-mirror` left as main's |
| `room_budget_history_with_little_left_…` | fails alone on our tree and on untouched main | pre-existing on main, unchanged |
| other `doop_agent_*` (5), `doop_recovery_discovery_timeout_*` | timeouts; same 5 fail on main under the same load; pass alone | load, pre-existing |
| `learning_fold_*` (2), `learning_e2e_fold_*` | lease transactions timed out under load | pass alone twice |
| `workflow_action_reconciliation_bounds_*` (2), `workflow_completion_final_write_expiry_*`, `provisioning_*`/`agent_address_create_*`/`department_directory_*`, `blueprint_journey_build_for_a_goal`, `workflow_mcp_verified_not_applied_*`, `room_transport_*` | persistence bound/lease timeouts under load | pass on the quieter fresh-DB rerun (`FBL-P06-R3-rerun-2.txt`) |
| `cloudroom_*` (9) | environment: Node 26 instead of pinned 24, `tsc` and plugin `node_modules` absent, so peers never built | plugin `npm ci` under Node 24; final gate runs with Node 24 first on PATH |
| room composer browser spec | 30 s locator timeout under load | final gate |
| Query statistics prerequisites | local Postgres lacks `pg_stat_statements.track` | environment |

Evidence: `logs/FBL-P06-R3-*.txt`.

## 8. Corrections (round `FBL-P06-B1-R4`)

| Finding | Change / evidence |
| --- | --- |
| F5 | `integrations/doop/document-editor.md`: read the three guides with `read_skill` (`doop-document-guide-1..3`, in order) before any other tool; `read_skill` only returns the attached guides and is not a Doop operation. `docs/doop-documents.md` (the model reads every section through `read_skill`; `read_skill` is received without a grant; the instructions have it read all three first) and `integrations/doop/README.md` aligned. `doop_agent_published_editor_approvals_and_worker_restart_reuse_one_canvas` now scripts three `read_skill` calls and asserts each tool result's slug and exact guide text (`logs/FBL-P06-B1-R4-doop.txt`, 1/1). Behaviour with a real model is not verified. |
| F6 | other `doop_agent_*` on this tree: reviewer's run 71/71 at `--test-threads=2` (`logs/FBL-P06-B1-R3-reviewB-doop.txt`); `/chat-mirror` pre-existing: main's own `html-injection-browser.mjs` on main's fixtures fails with exactly `['/ui/channels/…/chat-mirror']` (`logs/FBL-P06-R4-mainbase-html-injection.txt`). The release gate is therefore expected not to be fully green: the browser-protocol gate (this spec) and the DB suite (`room_budget_history_with_little_left_…`) carry these pre-existing main failures. |

## 9. Final release gate (round `FBL-P06-B1-R5`)

`PATH=<scratchpad>/bin:/opt/homebrew/opt/node@24/bin:$PATH ./scripts/check.sh` on R4 digest
`b38f9dad…`, Node v24.22.3, 2026-12-15 21:08–23:47, load 5–14 (log `logs/FBL-P06-R5-check-sh.txt`).
`check.sh` runs `stack-budget.sh`, the browser protocols and `check-css` as gates. Exit 1.

Passed (31): runner coverage, local-agent plugin tests and guards (133 + 14), generated CSS,
frontend protocols, deployment script tests, knowledge artifact preparation, Doop runner
boundaries, Doop probe protocols, formatting, patch whitespace, transport boundary, workflow-sample
boundary (+ tests), integration boundary (+ tests), integration docs, evidence validator fixtures,
fetch, offline compilation, clippy, test DB, migrations, SQLx metadata, compile tests,
conformance families, ignored browser fixture producers, lease budget, memory model preparation,
memory backup and restore, OpenBot and memory integration.

| Gate | Result | Classification / evidence |
| --- | --- | --- |
| Database-backed test suite | 6131 passed, 4 failed, 41 ignored (3739 s) | `blueprint_apply_competing_a_holder_past_the_lock_bound_…`, `provisioning_refusals_commit_a_receipt_and_no_effect` (lease renew past its 2 s bound), `doop_agent_observe_policy_…` (document timeout): load, pass alone (`FBL-P06-R5-db-failures-alone.txt`, 3/3). `room_budget_history_with_little_left_…`: pre-existing on main (§7). |
| Stack budget (2 MiB) | no overflow; 6126 passed, 9 failed ("tests failed for a reason unrelated to the stack budget") | rerun alone at `RUST_MIN_STACK=2097152`: 7 pass incl. `learning_fold_retires_absorbed_and_writes_one_revision` (`FBL-P06-R5-stack-failures-alone.txt`); `room_budget_history_…` pre-existing; `cloudroom_e2e_cut_points_…` passes at 2 MiB with Node 24 on PATH (`FBL-P06-R5-cloudroom-node24.txt`; main's worktree has no plugin `node_modules`, `FBL-P06-R5-mainbase-cloudroom.txt`). |
| Browser protocols | 53 passed, 3 failed of 56 | `html-injection` `/chat-mirror`: pre-existing (§8 F6). `room-composer-browser.mjs` (combobox timeout at line 349): fails identically on untouched main (`FBL-P06-R5-mainbase-browser-two-specs.txt`) — pre-existing. `building_view_unreadable_desk_and_webgl_fallback`: load; `departments-browser.mjs` 32/32 alone (`FBL-P06-R5-browser-two-specs.txt`). |
| Blueprint hold budget | FAIL: `blueprint_apply_timing_each_kind_stays_under_its_cost_budget` over budget (Units, OwnDesks, AgentUpdates, Archive, Restore) | **regression, corrected** — see below. |
| Retained workflow evidence | FAIL: hash mismatch `plan/.archive/departments/11-access-rules/phases/p02/docs/logs/11A-P02-mutation.txt` | pre-existing: same failure on untouched main (`FBL-P06-R5-mainbase-evidence.txt`); file unchanged since `e5a4d66a`. |
| Reproducible plugin package | FAIL "use the pinned Node runtime" | environment: pins exactly v24.21.0; machine has v24.22.3. Not run. |
| Query statistics prerequisites | FAIL | environment: local Postgres lacks `pg_stat_statements.track` (not preloaded). Not run. |
| Knowledge / Memory / Attribution production images | FAIL | environment: no Docker daemon. Not run. |
| Memory extracted service suite, memory standalone journey, attribution extracted service | FAIL `ModuleNotFoundError: tomllib` | environment: system Python 3.9.6 (needs ≥ 3.11). `services/` unchanged. Not run. |
| Attribution browser integration | FAIL "independent secure cookies" | pre-existing: `attribution_sso_browser_real_openbot_password_and_existing_session` fails identically on untouched main (`FBL-P06-R5-attribution-sso.txt`, `FBL-P06-R5-mainbase-attribution-sso.txt`). |
| Managed Doop service | FAIL `DOOP_TEST_UI_CHROME must name an executable sandboxed system Chrome` | environment. Not run. |

**Blueprint hold correction.** On our tree every timed apply was ~250–400 ms slower than on main
at the same load (`FBL-P06-R5-blueprint-hold-before.txt` vs `-mainbase-blueprint-hold.txt`).
Postgres statement logging of the timing test (`log_min_duration_statement=0` on the run's own
database) showed the apply's SQL takes ~38 ms; the rest was 0.4–0.6 s of client time with no
statement before every preview and apply (`FBL-P06-R5-blueprint-idle-gaps-ours.txt`, 43 gaps over
0.3 s; main 2). Cause: the test helper `apply_as` builds `BlueprintUseCases` inside the timed
region, and `test_support::provisioning_templates()` compiled every shipped template on each call
(twice per construction); p02 added a fifth shipped template (Learning analysis pass), making it
cost more than the per-unit budgets absorb. The production blueprint path compiles the catalogue once
at startup (the learning pass mode change, `learning/pass.rs:62`, and onboarding, `onboarding.rs:578`,
compile it per call — follow-up `FBL-P06-B1-S2`, not addressed here). Fix:
`provisioning_templates()` compiles the immutable `TemplateCatalogue` once per test process
(`OnceLock<Arc<_>>`) and hands each deployment a clone of the `Arc`. No budget was raised; the
timing now measures the apply alone (main's figures included catalogue compilation). After:
blueprint hold budget PASS 5/5 at load 11–15, every kind below main's time
(`FBL-P06-R5-blueprint-hold-after.txt`); fmt, clippy `--all-targets -D warnings` clean; focused DB
filters `blueprint provisioning templates company_agent` 305 passed, 0 failed
(`FBL-P06-R5-catalogue-focused.txt`). The full suite was not rerun after this test-only change.

**Not fully verified:** the plugin package, query statistics, Docker image, Python ≥ 3.11 service
and Doop gates could not run on this machine; the pre-existing failures above remain red on main.

## 10. Integration of the new `origin/main` (rounds `FBL-P06-B1-R6`, `-R7`)

After acceptance on `23e14cc0…` the work was committed locally as `8dfd11f2`. The fetch before
pushing found `origin/main` at `28f86caa` (`71297006` stable MCP idempotency key; `28f86caa` finish
fix-review-14-12-26). `git merge --no-ff --no-commit 28f86caa` applied without textual conflicts
(16 files changed on both sides, including the init migration).

| Check | Result | Log |
| --- | --- | --- |
| fmt, `git diff --cached --check`, fresh migrate, `sqlx prepare --check -- --all-targets` (no drift), clippy `--all-targets -D warnings`, `source_modules` 8/8 | PASS | `FBL-P06-R6-merge-gates.txt` |
| Full DB lib suite on the R6 tree (`c787939d…`, Node 24) | 6140 passed, 8 failed, 41 ignored (5334 s) | `FBL-P06-R6-merge-full-suite.txt` |
| B R6 review | CHANGES REQUIRED: `FBL-P06-B1-F7`; merge integration itself found no conflict | REVIEW.md |

**F7** (B): `provisioning_refusals_commit_a_receipt_and_no_effect` compiled the shipped catalogue per
dispatch inside a 3 s lease; the fifth template made it overrun. This corrects the "load" class given
to it in §7 and §9. Fix: `test_support::shipped_catalogue()` (one `Arc<TemplateCatalogue>` per test
process), used by `provisioning_templates()` and by every test helper that built a deployment from a
per-call compile (provisioning dispatch, agent API, assistant channels, onboarding authorization,
room turn e2e, message ingress, persistence onboarding); holds, domains and refused kinds unchanged.
Evidence: the test alone 5/5 at load 7–11 (`FBL-P06-R7-provisioning-alone-*.txt`); helper callers
362 passed, 2 failed (`FBL-P06-R7-helper-callers.txt`; `room_budget_history_…` pre-existing,
`blueprint_journey_build_for_a_goal` below); fmt/clippy PASS (`FBL-P06-R7-{fmt-diff,clippy}.txt`).
B R7 PASS on `48cc2d57…`.

Full-suite failures on the R6 tree, rerun on the R7 tree: `provisioning_refusals_…` (F7, fixed);
`room_budget_history_…` (pre-existing on main); `learning_fold_retires_absorbed_…`, five
`doop_agent_*` document tests and `blueprint_journey_build_for_a_goal` — persistence-bound and lease
timeouts under load (warnings `lease.renew`/`checkpoint.update` `not_applied`; the journey's apply
uses the production hold). In a parallel rerun at load up to 14, 19 of 22 passed
(`FBL-P06-R7-merge-failures-rerun.txt`). Single-threaded at load 7–10 all five remaining passed
(`FBL-P06-R7-merge-failures-serial.txt`). B saw the journey pass 3/3 alone. The journey's
load sensitivity is recorded on this tree (§7); it was not run on `28f86caa` alone.

Not rerun on the merged tree: browser protocols and the rest of `check.sh` (stack, lease and
blueprint hold budgets, service gates).

