# p06 reviewer findings (feedback-learning)

Common context for every entry below: date 2026-12-15; workflow `implement-opus-reviewed-2_4`;
task `TASK.md`, review `REVIEW.md`; batch B1, stage batch review; review-round note
`FBL-P06-B1-R1-REVIEW` (`agent-review-notes.md`); reviewer Fable 5.2 (`claude-fable-5-2`, effort as
set by root, stated medium); phase `p06`; worktree `/Users/mac02/dev/openbot` (`main`); reviewed
base/HEAD `9e03e67a`, artifact digest
`fea3b7559bae141ecebefccd23d4418f5ae2f7b663f38ed01f37695b6c0beef7`. None originates in a gated
p06 decision (p06 has none).

## FBL-P06-B1-F1 — `docs/workflow-language-v1.md` still says 28 step types

- **Classification:** actionable defect; severity medium (small fix, but a stated value the code
  contradicts in a deliverable this phase owns); category requirements / documentation.
- **Evidence:** `docs/workflow-language-v1.md:4` reads "the YAML shape, the binding language and the
  28 step types in `registry::TYPES`". `src/application/workflow/registry/mod.rs:61` is
  `pub const TYPES: [&str; 30]`, and line 87 of the same document says "the exact 30-name set".
  The sentence came from main (`e025cf0a`, where `TYPES` was 28) and merged without conflict next
  to p03's 28→30 edit of line 87. Required: 06 "Documentation … Name only configuration and checks
  the application actually reads and enforces"; AGENTS.md "Docs and UI copy state what is
  enforced"; assignment item (4) "check every stated value against code". `grep -rn '28 step'`
  finds only this line. No gate catches it (`check-integration-docs.py` passes).
- **Fix direction:** line 4 → 30 (or drop the number and refer to `registry::TYPES`).
- **Instruction lesson (observation):** a three-way merge that applies cleanly can still leave two
  sides' edits of the same fact disagreeing in one file. Candidate (scope: merge pre-steps in this
  workflow): after bringing in upstream, grep the merged docs for every count/limit the phase
  changed (here the `TYPES` size and catalogue revision), not only the conflicted hunks.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 R2 (digest `5f5eb0f3…682a`, note `FBL-P06-B1-R2-RECHECK`): **fixed** — line 4 reads "30 step types"; no other `28 step` occurrence.

## FBL-P06-B1-F2 — docs say the pass runs as "the manager who enabled it"; the code re-points `run_as` on every later mode or pass change

- **Classification:** actionable defect; severity low-medium; category documentation / authority.
- **Evidence:** `docs/learning.md:113` ("**`run_as`**: the manager who enabled it. The pass reads and
  applies only what that person may."), `docs/departments.md` ("runs on the department's own desk as
  the manager who enabled it"). `src/adapters/persistence/learning/pass.rs:207-235`:
  `needs_configure` is true when `state.configuration.run_as() != actor`, and the binding is then
  reconfigured with `run_as: actor`. `reconcile_department_pass_on` is called from the department
  mode write, the desk mode write (`learning/writes.rs:704`, `:766`) and `configure_pass`
  (`pass.rs:387`). So any manager who later changes the department's mode, one desk's mode, the
  interval or the analyst becomes the pass's `run_as` — including a manager cleared lower than
  the one who enabled it, which changes the pass's read ceiling (what it claims, "Skipped above
  level") and what it may auto-apply. The docs' own advice ("enable it again as a manager cleared
  for them") relies on this behaviour but the stated rule hides that an unrelated desk-mode change
  by someone else has the same effect. Inspection only; no test run for this.
- **Fix direction:** state the enforced rule in `docs/learning.md`, `docs/departments.md` (and
  `docs/workflow-operations.md` where it says "the pass's `run_as` manager"): the pass runs as the
  manager who last changed the department's or one of its desks' learning mode or the pass
  settings. (Changing the behaviour instead is a design change outside p06.)
- **Instruction lesson:** hypothesis — the doc sentence was taken from plan 03's wording rather than
  the reconcile code. No new instruction needed beyond the existing "docs state what is enforced".
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 R2 (digest `5f5eb0f3…682a`): **fixed** — `docs/learning.md:113` and `docs/departments.md:542` now state the manager who last turned learning on, changed a learning mode, or changed the pass settings, matching `pass.rs` reconcile. `docs/workflow-operations.md` only says "the pass's `run_as` manager", which is accurate.

## FBL-P06-B1-F3 — verification mapping leaves stand-ins unnamed and FBL-N006's NOT EXERCISED candidates without a disposition

- **Classification:** actionable defect (records only, no code change required by B); severity low;
  category verification.
- **Evidence:**
  1. J4 (06: "On an internal thread, a member says 'from now on quote in EUR'"):
     `learning_e2e_agent_suggestion_is_proposed_reviewed_and_followed` runs a desk workflow whose
     `agent.run` context is the literal `{"message": "From now on quote in EUR."}`, admitted by the
     owner on a members-only desk. No thread and no member message exist; `external = false` is
     asserted for that manual run. The tool, signal, pass, review and next-run parts are exercised
     through production entry points. TASK §4 "Stand-ins / not proved here" does not name this.
  2. J6 (06: "A learning from level-6 work"): the level-6 learning is added by hand
     (`add_manual` with `AccessLevel::L6`), not derived by a pass from level-6 signals. Absence at
     level 0, presence at level 6 and `content_level` 0/6 are asserted. Not named as a stand-in.
  3. Browser: TASK §4 says the specs "answer POSTs with canned router responses". True for
     `learning-browser.mjs` tests 1–2. The publish test answers the publish POST with a literal
     string written in the spec, and the skill history/diff/restored fixtures are rendered by page
     functions from hand-built `SkillRevision` values (`http_tests.rs`), not by the router or a
     real restore. The review-view fixture (`pages/workflow_decision/tests.rs:238`) has
     `folds: Vec::new()`, so fold cards in the review view have no browser coverage.
  4. FBL-N006 lists p05's NOT EXERCISED items as p06 candidates: Playwright publish/review views
     (publish view now covered; review view covered without folds), association-only recent-use
     hiding, recent-use truncation (>200 runs), committed-then-changed ModelOnly preparation. TASK
     and `FBL-P06-B1-R1.evidence.json` neither exercise nor disposition the last three or the fold
     cards.
- **Fix direction:** in TASK §4 name stand-ins 1–3 and what each leaves unproved (pointing at the
  earlier-phase tests that cover the real path where they exist), and record an explicit
  disposition (exercised / still NOT EXERCISED with reason) for each N006 candidate, mirrored as
  NOT EXERCISED entries in the next manifest.
- **Instruction lesson:** candidate (scope: integration phases) — when a prior notice lists
  "candidates" for the integration phase, TASK carries one row per candidate with a disposition.
  Evidence: this finding.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 R2 (digest `5f5eb0f3…682a`): **fixed (records)** — TASK §4 names the J4, J6 and browser stand-ins and carries a disposition row per FBL-N006 candidate; all remain NOT EXERCISED with reasons. They stay verification gaps, not passes.

## FBL-P06-B1-F4 — a rule that arrived with the merged main (`src/adapters/persistence/AGENTS.md`, fence hold time) is not met by `learning.gather` / `learning.apply`, and has no disposition

- **Classification:** actionable (an explicit disposition is required; whether that is a code change
  is root's/the user's call); severity medium; category changed applicable instruction /
  concurrency-liveness. Originates in p03's gated lock order (FBL-N004), not in p06 code.
- **Evidence:** main `9e03e67a` adds to `src/adapters/persistence/AGENTS.md`: "Hold `lock_fence`
  only to recheck and write, because it locks the company row. Every lease claim and renewal in
  that company then waits. Do bulk reads before taking the fence and recheck what they depend on
  under it". `learning_steps/mod.rs:126-136` (`lock_fenced_facts`) takes `lease::lock_fence` as the
  first act of both handlers (`gather.rs:37`, `apply.rs:76`); every later read runs under it:
  department/desk/step/caps loads, up to 25 signals, all concerned learnings, the 30-day
  `run_practices` effectiveness aggregates and the `learnings_with_scope_runs_on` EXISTS scans
  over `workflow_runs`/`workflow_executions` (`gather.rs:1025-1062`), and in apply the scope locks,
  cap counts and skill writes. p03 accepted this before the rule existed; FBL-N007 records the
  merge but not this rule. Not measured: I ran no timing or contention test, so impact on a large
  company is unverified, not demonstrated.
- **Fix direction:** either move gather's bulk reads ahead of the fence with a recheck under it (as
  `knowledge_checkpoint.rs` does), or record in TASK/COORDINATION an explicit disposition with the
  bound that makes the hold acceptable (caps, 25 signals, which scans are index-backed) and who
  agreed to it.
- **Instruction lesson:** observation — upstream instruction changes that arrive in a merge are
  not surfaced by the conflict list. Candidate (scope: this workflow's merge pre-step): diff every
  `AGENTS.md` across the merge and list each new rule with an applies / does-not-apply disposition.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 R2 (digest `5f5eb0f3…682a`): **fixed for gather, dispositioned for apply** — `gather.rs` now calls `prefetch_effectiveness_on` before `lock_fenced_facts`; the 30-day `run_practices` counts and the scope-had-runs scans run there with plain SELECTs (no row locks, so FBL-N004's lock order is unchanged; `resolve_run_desk_on` takes none). Under the fence only ids absent from the prefetch are read, so results stay complete when a learning appears in between or when a deferred signal's step was not `pending` at prefetch time. `learning_fold_effectiveness_counts_idle_and_review_view` asserts reported ⊆ prefetched (10 learnings) and still asserts the effectiveness values; B reran it with `learning_pass_`, the fold and quiet journeys: 27/27 (`logs/FBL-P06-B1-R2-reviewB-gather.txt`). `learning.apply` keeps its reads under the fence with a recorded reason (bounded by caps and the pass's own decision, TASK §6) — accepted by B as a disposition by inspection; hold time was not measured in either handler.

## FBL-P06-B1-S1 — optional suggestions (not acceptance-blocking)

- **Classification:** optional suggestions; category documentation / test strength.
- **Evidence and suggestions:**
  1. `docs/departments.md` and `docs/learning.md` call it "the desk's Learning page, linked from
     desk settings"; `pages/channel_settings.rs` loads it as a lazy card inside desk settings
     (`/ui/channels/{id}/learning`). "Learning card in desk settings" would match the UI.
  2. `docs/learning.md:115`, `docs/departments.md`, `docs/workflow-operations.md` say the pass is
     bound "on the department's own desk"; `pass.rs:500-505` falls back to the desk being enabled,
     else the earliest non-public desk, else the earliest desk, when the department (the company
     root) has no own desk.
  3. `skill-bundle-browser.mjs` asserts `restore.form.expected_revision_id` equals the compare
     form's default "to" value; asserting the known current id (`Uuid::from_u128(904)`) would make
     "the current revision is the expected one" independent of the compare form's defaults. The
     compare click asserts the request's `from`/`to` but not the swapped diff.
  4. 06 asks for the release-gate commands, results and executed-test counts to be recorded "in
     this file" (`06-integration-and-release.md`), which is inside the snapshot: recording them
     changes the digest, so plan for a recheck of that delta.
- **Resolution history:** 2026-12-15 open (optional).
  - 2026-12-15 R2: items 1–2 taken (docs reworded, verified); item 3 declined by the author with a reason (acceptable, optional); item 4 stands as a process note for the release-gate record.

## FBL-P06-B1-F5 — the shipped Doop editor instructions and `docs/doop-documents.md` still assume inlined guides

- **Context:** 2026-12-15; round note `FBL-P06-B1-R3-RECHECK`; stage correction recheck (release-gate triage delta); digest `c80255b72525a237971daec2c3820f0f3ef6d2d0a5b4cc3cf4a43061eb51d845`; other context as the header above.
- **Classification:** actionable defect; severity medium; category correctness of a shipped integration / documentation. Originates in p04's on-demand rule meeting an integration written for inline skills; surfaced by the R3 test change.
- **Evidence:** the three Doop guide skills total 29,947 bytes, above `INLINE_SKILL_BYTES`, so the editor's preamble now lists them and offers `read_skill` (asserted by the updated `doop_agent_published_editor_approvals_and_worker_restart_reuse_one_canvas`: listing present, guide text absent, `read_skill` in the tool set). That change is the plan's rule (04 Batch C.3 — general, it does not name Doop) and the test now states it honestly. But the text the editor is published with was not updated:
  - `integrations/doop/document-editor.md:3` (included by `doop_document_tests.rs:61` and named in `docs/doop-documents.md:9` as the editor's instructions): "Read all three attached Doop guide Skills before using any tools … Use only the five published operations: get_canvas, get_frame, create_frame, edit_frame_html, get_frame_screenshot." Reading a guide now *is* a tool call, to a sixth tool the instructions exclude. A model that follows them literally never sees the guide.
  - `docs/doop-documents.md` (the paragraph after the R3 addition): "The native model receives every section in its preamble." and "the recipe therefore supplies the reviewed snapshot before editing instead of calling that tool." Both are now false; the R3 sentence two paragraphs above says the opposite.
  - `integrations/doop/README.md`: "The editor retains its five selected tools and receives the full guide through those published Skills" — it now has six tools and receives the guide only if it calls `read_skill`.
  No test drives the editor calling `read_skill` in the Doop flow (the scripted model never asks for a guide); generic `read_skill` behaviour is covered by p04's tests. Behaviour with a real model is not verified either way.
- **Fix direction:** update `document-editor.md` to tell the editor to call `read_skill` for each of the three listed guides before any Doop operation and to treat `read_skill` as allowed beside the five Doop operations; correct the two stale sentences in `docs/doop-documents.md` and the README wording; have the Doop agent test script one `read_skill` call and assert the returned guide text, so the shipped path is exercised. (If the instruction text is pinned by a digest or fixture, refresh it in the same change.)
- **Instruction lesson:** observation — a rendering rule that switches on total size changes behaviour for every existing consumer above the threshold. Candidate (scope: plans that add a size-triggered mode): list existing shipped agents/integrations over the threshold and update their instructions and docs in the same phase. Evidence: this finding; the consumer was found only by the release gate.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 R4 (digest `b38f9dad…c219`, note `FBL-P06-B1-R4-RECHECK`): **fixed** — `document-editor.md` tells the editor to call `read_skill` for the three guides in order before any other tool and says it is not a Doop operation; `docs/doop-documents.md:29` and the README are aligned. The published-editor test scripts three `read_skill` calls and asserts each result's slug and exact guide text (author 1/1; B reran it with three other Doop tests: 4/4, `logs/FBL-P06-B1-R4-reviewB-doop.txt`). Behaviour with a real model remains unverified.

## FBL-P06-B1-F6 — two triage classifications rest on weaker evidence than TASK §7 states

- **Context:** as F5.
- **Classification:** actionable (records only); severity low; category verification.
- **Evidence:**
  1. "other `doop_agent_*` (5) … pass alone": the cited logs show them passing on untouched main (`FBL-P06-R3-mainbase-run.txt`, 4 of them) and failing by timeout on both trees under load, but on this tree only two Doop tests were rerun alone (`FBL-P06-R3-doop-alone.txt`). B's run closes the gap: `doop_agent_ workflow_harness_ jsonb_row_context_checkpoint department_context_follows autonomous_agent_authoring_catalog_builtin`, `--test-threads=2`, own DB → 71 passed, 0 failed (`logs/FBL-P06-B1-R3-reviewB-doop.txt`). TASK should cite a this-tree pass.
  2. `html-injection-browser.mjs` `/chat-mirror` "pre-existing failure on main": supported by inspection only (HEAD's `channel_settings.rs:416` requests the card; HEAD's spec has no `chat-mirror` handler; the R2 gate log lists both `/chat-mirror` and `/learning` as unexpected). The spec was not run on the mainbase worktree. So the spec, and with it the "Browser protocols" gate and the matching CI step, still fails on this tree.
  3. `room_budget_history_with_little_left_…` failing on untouched main is supported by `FBL-P06-R3-mainbase-run.txt` and both `fold-alone` logs.
- **Fix direction:** cite B's log (or an author rerun) for 1; for 2 either run the spec on mainbase or mark the classification "by inspection"; state in the release record that `check.sh` is not fully green and name the two remaining pre-existing failures, so no full-verification claim is made.
- **Instruction lesson:** none new; "do not claim full verification when required checks could not run" already covers it.
- **Resolution history:** 2026-12-15 open.
  - 2026-12-15 R4 (digest `b38f9dad…c219`): **fixed (records)** — TASK §8 cites the this-tree 71/71 run; `logs/FBL-P06-R4-mainbase-html-injection.txt` shows main's own spec failing on main's fixtures with only `/chat-mirror` unexpected; TASK §8 states the gate is not expected to be fully green and names both pre-existing failures.

## FBL-P06-B1-S2 — optional: production also compiles the shipped catalogue outside startup

- **Context:** 2026-12-16; round note `FBL-P06-B1-R5-RECHECK`; stage correction recheck (final release gate); digest `23e14cc0e631d127c2cd7d9213c0023b8184f547705ae8148a6eca425048f441`; other context as the header above.
- **Classification:** optional suggestion (not acceptance-blocking); category performance / record accuracy.
- **Evidence:** TASK §9 says "Production compiles the catalogue once at startup". That holds for the blueprint apply path (`src/infra/workflow.rs:371`), which is what the hold budget measures. Two other production sites compile `TemplateCatalogue::shipped` per call: `src/adapters/persistence/learning/pass.rs:62` (`provisioning_deployment`, called from `reconcile_department_pass_on` inside the mode-change transaction, whose caller holds the company write lock) and `src/adapters/http/routes/onboarding.rs:578` (already on main). The R5 timing logs show the compile costs roughly 130 ms on main and roughly 390 ms on this tree in a debug build; a release build was not measured. The path is a manager changing a learning mode, so it is rare.
- **Suggestion:** pass the startup catalogue into the learning persistence (or compile before taking the lock) in a follow-up, and narrow the TASK sentence to the blueprint path.
- **Resolution history:** 2026-12-16 open (optional).

## FBL-P06-B1-F7 — `provisioning_refusals_commit_a_receipt_and_no_effect` compiles the catalogue ten times inside a 3-second lease; with this plan's fifth template it fails

- **Context:** 2026-12-16; round note `FBL-P06-B1-R6-REVIEW`; stage integration review of the merge of `origin/main` `28f86caa` into accepted commit `8dfd11f2` (staged, uncommitted); digest `c787939dcb0ff38d1189c9cc684a743132d827163672d366fca5d641c0a88de1`; other context as the header above.
- **Classification:** actionable defect; severity medium; category verification / test robustness. Not caused by the merge: the code is identical at `8dfd11f2`. It is the same root cause as R5's blueprint hold correction, in a second helper that correction did not reach. It corrects the "load" classification of this test in TASK §7 and §9, which B accepted in R3 and R5.
- **Evidence:** `src/adapters/persistence/workflow/provisioning_dispatch_tests.rs:21-27` defines its own `templates()` that calls `TemplateCatalogue::shipped(...)` on every call; `dispatch(&f)` (line 29-33) calls it for every dispatch. The test claims one lease with `policy()` = 3 s (`lease_tests.rs:15-16`), then runs five iterations of two dispatches each; the first dispatch of each iteration ends in `lease::live_window(...).ok_or_else(conflict)` (`action_dispatch.rs`, `local`). R5's logs put one compile at roughly 130 ms on main and roughly 390 ms on this tree (debug), so ten compiles alone approach or exceed the lease. Observed: B's runs on the merged tree, own fresh DB, load 8–13: 1 failure in the 126-test focused run and then **7 of 7** failures alone, three of them single-threaded (`logs/FBL-P06-B1-R6-reviewB-merge.txt`, `-provisioning-alone-{1..5}.txt`), always `Conflict("Workflow lifecycle revision or command conflict")` at `committed` ← line 408, with no persistence-bound warning. The same signature appears before the merge in `FBL-P06-R3-rerun-1.txt` and the R5 gate (`FBL-P06-R5-check-sh.txt`); it passed only when run on a quieter machine (`FBL-P06-R5-db-failures-alone.txt`, `FBL-P06-R5-catalogue-focused.txt`). Not established by execution: that the test passes on `28f86caa` alone under the same load (no main worktree was available), so the comparison with main rests on the R5 compile timings.
- **Fix direction:** have this file's `templates()` share one compiled catalogue (reuse `test_support::provisioning_templates()`' `OnceLock`, minding that that helper adds `.with_suite_hold()` and this one does not, or cache locally); do not lengthen the lease. Then rerun `provisioning_dispatch` under load. Other test helpers that compile the catalogue per call (`agent_api_tests.rs:308`, `assistant_channels_tests.rs:72`, `onboarding_authorization_tests.rs:52`, `room_turn_e2e_tests.rs:25`, `message_ingress_tests.rs:130`, `onboarding/tests.rs:199`) are worth the same treatment if any sits inside a lease or timed region; B did not check each.
- **Instruction lesson:** observation — a failure seen only under load was classified as load because it passed alone, without asking why this test and not its 29 siblings. Candidate (scope: release-gate triage in this workflow): a "load" classification names the bound that was exceeded and what consumes it; a test that passes alone is not thereby unrelated to the change. Evidence: this finding and R5's blueprint correction share one cause.
- **Resolution history:** 2026-12-16 open.
  - 2026-12-16 R7 (digest `48cc2d57…4430`, note `FBL-P06-B1-R7-RECHECK`): **fixed** — `test_support::shipped_catalogue()` compiles the catalogue once per test process and every test helper that compiled it per call now uses it; each helper keeps the hold it had (`provisioning_templates()` still adds the suite hold, the others still add none). No lease or budget changed. Replay of the reported scenario by B on the corrected tree, alone and single-threaded at load 10–12: 4 of 5 pass (`logs/FBL-P06-B1-R7-reviewB-provisioning-alone-{1..5}.txt`), against 0 of 7 before; the lease-expiry `Conflict` did not recur. The one failure is a different, named bound: `DatabaseTimeout("Workflow action.local not applied: persistence bound elapsed before commit")`. So the test is no longer broken by the catalogue compile but can still time out on a heavily loaded machine. Author: 5 of 5 at load 7–11.
