# 10B-P07 — Integration and final verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- **Phase.** p07 of plan 10 (`plan/10-blueprints/07-integration-and-final-verification.md`), workflow
  implement-opus-reviewed-2_4, records `plan/10-blueprints/phases/p07/docs/`.
- **Roles.** Root = A: Opus 5.5 (`claude-opus-5-5`), effort xhigh as confirmed for this session. B = Fable 5.2 agent
  `a3953935b8f2e5cc0` (reports low effort; medium requested, not controllable), continued via SendMessage.
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `964626c3`; all plan 10
  work uncommitted (p01–p06 preserved as this phase's starting state).
- **Starting artifact.** p06 accepted in phase at `67fbae0be7cb3ec1f52adf1725154db8e83aff21b7290a05149f4859969ff469`.
- **Standing authorization.** "when this plan is complete, commit and start with next plan"; the user's word is
  asked before committing plan 10 (records rule). Don't run `scripts/reset-db.sh`. Run `trail check` before any
  commit.

## Coordination

`plan/10-blueprints/COORDINATION.md` r24 (checked 2026-12-01). Notices targeting p07: `10B-C005` r1 (verification of
carried procedures), `10B-C006` r5 (final gate: count `blueprint.hold_cancel_unavailable`, re-measure release
figures alone, the serial gate `scripts/blueprint-hold-budget.sh`), `10B-C007` r6 (item 15: plan and preview accept
a provisioning grant on a new agent that apply refuses — p07 decides; the final gate).

## README proposals (07 "Order": record before starting)

Proposals 1–5 under "Proposed here, confirm before implementation": 1, 2, 4 and 5 confirmed, 3 declined (README
decisions 5–6, user 2026-11-28). Every batch depends only on confirmed proposals.

## Carried in

From p05/p06 (p06 TASK "Phase p06 combined check", "Phase p06 acceptance"): browser check of the department page
not exercised (no script); add the CSS gate (it is in `scripts/check.sh`); the intermittent
`agent_address_create_builder_places_the_agent_in_a_department`; `10B-P06-PH-R1-S1` (one docs sentence: a desk
staffed by the Builder answers `provisioning.approval_unavailable`); `10B-P06-B1-R2-S1` and `10B-P06-B2-R1-S1`
(kept, recorded); timing tests and release figures; `hold_cancel_unavailable` count (C006 item 12).

## Batches

- **B1 = 07A** complete journeys (`blueprint_journey_`) and regression filters, the C007 item 15 decision, and the
  carried docs sentence. No architecture gate unless item 15 changes plan (decided in B1, see below).
- **B2 = 07B** the final full-suite gate on a fresh disposable database, once, with the completion record.

## B1 progress (07A)

- **C007 item 15 decided (p07)**: a person's plan refuses a new provisioning grant (`blueprint.provisioning_grant`,
  `agent_rules::check_person`); C007 r7 item 16 (COORDINATION r25). Tests updated: `blueprint_plan_agent_rules_refuse_granting_a_provisioning_tool`
  (person refused too), `blueprint_apply_by_a_person_cannot_grant_apply_blueprint` (refused at preview and apply).
  Docs: `docs/blueprints.md` and `docs/agent-builder-context.md` (plan refusal; the carried `10B-P06-PH-R1-S1`
  sentence: a desk staffed by the Builder has no approvers). Suite `blueprint provisioning_runtime_tests
  builtin_agent_library agent_builder`: all passed except two load timeouts (`agent.unresolved` retryable;
  engine never reached) that pass alone (load average ~20).
- **Journey 1** `blueprint_journey_build_for_a_goal` (`src/adapters/persistence/workflow/blueprint_journey_tests.rs`,
  mounted under `provisioning_runtime_tests`): PASS. Deviation: the template is bound on the goal's second desk
  (`launch-plans`), because a unit created with a lead already answers on its own desk through the lead's binding,
  so one message there starts two runs; the own desk would make the scripted turns race. After the approval the test
  now also asserts the Builder's last turn read a success receipt (`replayed`, no `blueprint.` code): a refused or busy
  apply also replies, which made a load failure (below) surface later as `RowNotFound` for the unit.
- **Journeys 2–5** in `src/adapters/persistence/blueprint_journey_documents_tests.rs` (mounted in `department_tests.rs`
  as `blueprint_journey_documents`), all PASS:
  - 2 `blueprint_journey_change_a_unit_from_its_export`: export → (prompt edit + admin added, as YAML edits) previews
    exactly `add_member` + `update_agent`; another agent's prompt edited in the product (`save_company_agent`) → the
    apply commits; then the same agent edited → `Stale`, nothing written, the new preview's digest is the fresh one and
    its `update_agent.changes.prompt` is `{from: "Edited in the product.", to: …}`.
  - 3 `blueprint_journey_recreate_a_company_from_its_root`: a root with a goal unit, skill, agent (built-in + MCP grant),
    carried procedure, desk binding with a schedule, room, roles, budget and child unit, applied then exported; the
    export names every kind and `omitted` names the MCP, HTTP and model connections. Fresh database: with the root slug
    edited in, the first plan's refusals are all `unknown_reference` in one answer and name every person the document
    names (member; owner as `run_as`) and the MCP connection. With the connections created and people mapped, the
    apply commits and the export equals the first (slugs and addresses mapped back). Root membership is the company's
    and is not written, so the admin is not named (recorded). Test helper `connections_with(f, unit, endpoint)` split
    from `connections` (a grant refuses the export fixture's secret-marked endpoint, which is immutable).
  - 4 `blueprint_journey_share_a_unit_with_another_company`: an exported unit applied in a fresh database under the
    importer's `Partners` unit after three text replacements; the unit's parent is `Partners`, the edits hold, the
    export equals the edited text, and a `parameters:` key is refused by the parser.
  - 5 (reviewer case) `blueprint_journey_a_reviewer_role_held_only_by_an_agent_is_refused`: a goal whose deciding
    sponsor is its lead agent, bound to `goal-plan-approve-dispatch`, is `role_unfilled` at plan; apply is `Refused`;
    no unit is written.
- **Journey 5 mapping** (each ends with no write, visible as a refusal, disabled approval or refused apply):
  self-grant by message → `blueprint_tool_read_and_plan_answer_within_the_run_unit` (`blueprint.self_change` through
  the plan tool) and `blueprint_plan_agent_rules_refuse_*`; sibling unit → `blueprint_tool_scope_a_child_run_reaches_down_not_up_or_across`,
  `blueprint_tool_refuses_outside_the_run_unit_and_asks_no_one`; public desk →
  `blueprint_tool_agent_origin_rules_refuse_public_access_and_provisioning_grants`; agent-held reviewer role → the new
  journey test; approver not managing the target → `blueprint_approval_locks_a_member_approver_before_the_company`,
  `blueprint_approval_competing_the_approvers_role_removed_while_the_apply_waits`; stale while parked →
  `blueprint_tool_apply_a_plan_gone_stale_after_approval_is_refused`, `blueprint_plan_stale_or_unavailable_disables_approve`,
  `blueprint_page_stale_apply_rerenders_with_what_changed`.
- **Item 6 concurrency** `cargo +1.95.0 test --locked --offline --lib -- blueprint_apply_competing_ blueprint_approval_competing_ blueprint_procedure_competing_ blueprint_apply_hold_ --test-threads=2`:
  12 passed, 4 ignored (the timing hold tests run alone by `scripts/blueprint-hold-budget.sh`, B2), load ~26
  (`logs/10B-P07-B1-concurrency.txt`). Worker loss: `blueprint_approval_competing_a_worker_lost_before_commit_leaves_one_application`;
  no partial setup after a late failure: `blueprint_apply_competing_past_the_deadline_refuses_before_the_next_step`,
  `blueprint_apply_hold_a_late_cancel_spares_the_next_transaction`; lock order with a product write:
  `blueprint_procedure_competing_…`, `blueprint_apply_competing_an_archive_racing_the_apply_refuses_the_apply`.
- **Item 7 regressions** `… -- blueprint_ department_ agent_default_desk agent_direct_address agent_address_create company_agent channel_create assistant_channel workflow_action_approval_ http_tool workflow_decision_ manages_unit_ delegated_admin_ administration_audit_ unit_archive_ goal_unit_ room_authorization_ room_scopes_ room_ui_ room_membership_competing_ provisioning_directory catalog_tests`:
  575 passed, 1 failed, 5 ignored at load ~29 (`logs/10B-P07-B1-regressions.txt`). The failure was
  `blueprint_journey_build_for_a_goal` (`RowNotFound` for `launch` after the reply); it passes alone. Diagnostic added
  (above); reproduction run `… -- blueprint_ department_ workflow_action_approval_ workflow_decision_ unit_archive_`:
  429 passed, 0 failed, 5 ignored at load ~11–17 (`logs/10B-P07-B1-regressions-rerun.txt`); not reproduced.
  Recorded as a load-sensitive runtime test, like p07's other load timeouts; the diagnostic names the apply's answer
  if it recurs (final gate).
- **B1 checks.** Journeys `… -- blueprint_journey_`: 5 passed (`logs/10B-P07-B1-journeys.txt`); `cargo +1.95.0 fmt --all -- --check`
  PASS; `cargo +1.95.0 clippy --locked --offline --lib --tests` PASS with the 10 unrelated warnings p06 recorded, none in
  changed files (`logs/10B-P07-B1-fmt.txt`, `logs/10B-P07-B1-clippy.txt`).

## B1 corrections (R1 → R2)

- **10B-P07-B1-R1-F1** (list_company_agents had no logged run; the earlier provisioning suite had no log): the
  callers of `list_company_agents` run by name with the earlier suite — `… -- delegated_admin_agent_managed_lists_and_any_placement_share_the_same_predicate provisioning_in_a_child_run_acts_for_the_roots_requester autonomous_agent_authoring_catalog_builtin_choices_do_not_offer_builder_or_slots company_owner_agent_crud_flow_works members_read_agents_and_admins_manage_them provisioning_runtime_tests builtin_agent_library agent_builder`:
  24 passed, 0 failed, each named test 1 (`logs/10B-P07-B1-R2-list-agents-and-provisioning.txt`, load ~17). The two
  earlier load timeouts were recorded by kind only (`agent.unresolved` retryable; engine never reached), not by name;
  none recurred here.
- **10B-P07-B1-R1-S1** taken: (a) journey 1 asserts exactly one application row (`fetch_all` + length 1); (c) the
  alias case is real (a `builtin` grant may state an `alias`; apply's `assignments` reuses a live binding only when
  alias and choice match, and the save refuses a new provisioning binding), so `grants_provisioning` now compares
  (alias, tool) pairs, for both origins; test `blueprint_plan_agent_rules_a_held_provisioning_tool_keeps_its_alias`
  (kept under its alias plans nothing; restated as `propose_setup` is `provisioning_grant`). (b) journey 5's
  self-grant is mapped to the plan tool's `blueprint.self_change`, not a message-started run: kept as mapped (the
  outcome is covered; the Builder's message path is journey 1's).
- **R2 checks.** `… -- blueprint_plan_agent_rules_ blueprint_journey_ blueprint_apply_by_a_person blueprint_tool_agent_origin_rules`:
  14 passed (`logs/10B-P07-B1-R2-focused.txt`); fmt PASS (`logs/10B-P07-B1-R2-fmt.txt`).
- **Completion record note** (B): journey 1 does not exercise "the binding on its own desk"; say so in 07's record.

## B1 acceptance

- **Accepted in phase** at `fed9f58528bea091f1906c88e50cb314f0c52d2c82a1963c9ed65da07126b44a` (root recomputed
  2026-12-01): B's PASS `10B-P07-B1-R2` (note `10B-P07-B1-R2-N1`), `10B-P07-B1-R1-F1` closed, S1 taken or dispositioned,
  evidence R2 valid (3 PASS). Carried to B2: the timing hold tests (serial gate), journey 1 must pass in the full suite
  (a recurrence is a failure to explain), the completion-record note on journey 1's desk.

## B2 progress (07B)

- **Full gate** `DATABASE_URL=postgres://mac02@localhost:5432/postgres RUSTUP_TOOLCHAIN=1.95.0 scripts/check.sh` (check.sh
  creates its own fresh owned database from that maintenance URL and drops it on exit; TEST_DATABASE_URL unset),
  target `scratchpad/target-b3`, started 23:35 at load ~6–11; log `logs/10B-P07-B2-check.txt`. Docker is not running
  (image gates will be unavailable, not passed).
- **Plan paths.** All eight plan 10 paths (README, 01–07) occur exactly once in `NO_BACKWARD_COMPATIBILITY_NOTES`.
- **Links.** p06's link checker over the changed docs, plan 10 files and p07 records: 17 files, 0 errors
  (`logs/10B-P07-B2-links.txt`).
- **Bounds.** No existing ceiling rose: no change to `.cargo/config.toml`, `scripts/stack-budget.sh`,
  `scripts/lease-budget.sh` or any `STACK_BUDGET_KIB` / `RUST_MIN_STACK` / `RUNTIME_THREAD_STACK_BYTES` value.
- **Graph.** `trail build` exit 0 (`logs/10B-P07-B2-trail-build.txt`).

### Full gate result (run 1, 2026-12-01 23:35 → 2026-12-02 ~01:40)

`check.sh` exit 1. PASS: runner coverage, local-agent plugin tests, generated CSS, frontend protocols, deployment
scripts, knowledge artifact tests, Doop runner boundaries and probe protocols, formatting, patch whitespace, workflow
sample and integration boundaries (and tests), integration documentation, workflow evidence fixtures and retained
evidence, locked fetch, offline compilation, test database, migrations, SQLx metadata matches the migrated schema,
compile tests, conformance families, ignored browser fixture producers, browser protocols, lease budget, memory model
preparation, memory backup and restore, OpenBot and memory integration. FAIL, triaged:

| Gate | Cause | Disposition |
| --- | --- | --- |
| Database-backed suite | 5562 passed, 2 failed: `rendered_markup_carries_no_inline_javascript` and `doop_agent_current_preparation_reaches_ready_before_model_io` | see below |
| `rendered_markup_carries_no_inline_javascript` | **Plan 10 regression (p06 escape)**: hostile test inputs `<script>alert…` in `pages/company_departments/blueprint.rs` (test module) and `routes/ui_department_blueprint_tests.rs`; the guard exempts only files named `tests.rs` and literals where `<script>` closes the string | fixed: both inputs written as `concat!("<script>", …)`; `… -- rendered_markup_carries_no_inline_javascript blueprint_page_ blueprint_ui_` 10 passed (`logs/10B-P07-B2-fix-focused.txt`). p06's focused set did not include this guard. |
| `doop_agent_current_preparation_reaches_ready_before_model_io` | expects `prepared["version"] == 7`; `PREPARED_AGENT_VERSION` is 9 since `358e662a` (agent-workflow-call, 2026-11-24); fails alone, deterministically | **pre-existing, unrelated**: neither the test nor the constant is in plan 10's diff (both equal HEAD). Left unchanged, reported. |
| Stack budget | its suite run hit the same two failures: "tests failed for a reason unrelated to the stack budget"; no overflow | rerun after the fix (below) |
| Blueprint hold budget | `blueprint_apply_timing_…`: Removals 8.40 ms/unit over its 8 ms (other gates' and sessions' load) | rerun alone at load ~3: 5 passed, Removals 5.68 ms/unit (`logs/10B-P07-B2-hold-budget-rerun.txt`); no budget changed |
| Clippy (`-D warnings`) | 10 lints (9 `redundant_field_names`, 1 boolean) in files plan 10 does not change (equal to HEAD) under 1.95.0 clippy; CI uses `stable` (1.99.1 here) | checked with stable (below) |
| Transport abstraction boundary | `rg` is not on the gate's `PATH` (ripgrep here is a shell function over the Claude binary): the check's searches fail and its self-test reports "gate accepted rig in application" | **runnable, PASS** with ripgrep 14.1.1 on `PATH` (a wrapper in scratchpad): self-test and check both exit 0 (`logs/10B-P07-B2-R2-transport-boundary.txt`; B confirmed independently) |
| Reproducible plugin package | Node v26.13.1, the package pins v24.21.0 | environment, unavailable |
| Query statistics prerequisites | server lacks `pg_stat_statements.track` (not preloaded) | environment, unavailable (no server reconfiguration) |
| Knowledge / Memory / Attribution production images | Docker daemon not running | environment, unavailable |
| Memory extracted suite, memory standalone journey | system Python 3.9 has no `tomllib` | **runnable**: rerun with Python 3.13 first on `PATH`, as plan 09 did, with check.sh's `MEMORY_TEST_DATABASE_URL` (the maintenance URL): extracted suite 178 passed and exit 0, standalone journey exit 0 — **PASS** (`logs/10B-P07-B2-R2-memory-gates-py313.txt`) |
| Attribution extracted service | system Python 3.9 has no `tomllib` | environment: with Python 3.13 plan 09 recorded it failing only on the missing `jsonschema` module (`plan/09-rooms/phases/p06/docs/TASK.md:307`); plan 10 changes nothing under `services/` |
| Attribution browser integration | `attribution_sso_browser_real_openbot_password_and_existing_session` fails at stage "independent secure cookies" | **pre-existing failure, not a missing prerequisite**: plan 09 recorded the same test failing at the same stage (`plan/09-rooms/phases/p06/docs/TASK.md:308`); plan 10 changes no session, cookie, login or attribution code; root cause not established |
| Managed Doop service | `DOOP_TEST_UI_CHROME` names no sandboxed system Chrome | environment, unavailable |

- **C006 item 12 (count `blueprint.hold_cancel_unavailable`).** The test binaries install no tracing subscriber
  (0 `WARN` lines in either log), so a log count from the suite is 0 by construction, not evidence. The production-
  limit hold tests do assert the effect: the row is free within ~1 ms of the hold's end (`…gives up at 1.511s, row
  free at 1.512s of a 1.5s end`; `…stopped at 303.7ms, free at 304.3ms of a 300ms end`), which needs the cancel sent;
  so no cancel was unavailable in those runs on the test server. A deployment's count is its logs' (docs/deploy.md).
- **C006 release figures, re-measured alone** (`cargo +1.95.0 test --release --locked --offline --lib --
  blueprint_apply_timing_each_kind_stays_under_its_cost_budget --ignored --test-threads=1 --nocapture`, three runs at
  1-min load 5.3–5.9, `logs/10B-P07-B2-cost-release.txt`; the earlier two runs in that file's history were at load ~23
  and printed no figures, discarded). Time at the 384 budget, per kind (min–max): Removals 0.94–1.00 s, Restore×8
  0.81–1.05 s, Agents 0.88 s, Restore×1 0.77–0.84 s, Units 0.64–0.67 s, Archive×1 0.57–0.59 s, OwnDesks 0.43–0.45 s,
  Archive×4 0.38–0.40 s, AgentUpdates 0.37 s, Procedures 0.35–0.36 s, Archive×8 0.30–0.32 s, ProcedureUpdates 0.29 s.
  Every kind stays under the 1.25 s last-step deadline (headroom ≥ 0.2 s). Recorded against p05's design: Removals is
  now ~2.5 ms/unit release (p05 ≈ 2.0 ms), so a full plan of the costliest kind takes ~1 s rather than p05's ~0.77 s;
  no bound or weight changed.
- **Stack budget rerun after the fix** (`scripts/test-network-isolation.sh scripts/stack-budget.sh --offline`,
  RUSTUP_TOOLCHAIN 1.95.0, `logs/10B-P07-B2-stack-budget.txt`): the whole suite at 2048 KiB, 5563 passed, 1 failed
  (the pre-existing Doop test), 37 ignored; "overflowed its stack" occurs 0 times, the depth-8 document test
  (`blueprint_document_deepest_admitted_unit_tree_reaches_the_depth_rule_in_both_encodings`) passes; the script exits
  101 ("unrelated to the stack budget"). This run is also the full suite's rerun after the fix.
- **Clippy as CI runs it** (`RUSTUP_TOOLCHAIN=stable cargo clippy --locked --all-targets -- -D warnings`, stable
  1.99.1, `logs/10B-P07-B2-clippy-stable.txt`): 9 `redundant_field_names` in 8 test files, none changed by this plan
  (each equals HEAD); the boolean lint fires only under 1.95.0. Pre-existing, unrelated, reported.
- **CI comparison.** check.sh runs every required CI step: run-counts and SSE are in its "Frontend protocols" gate,
  the browser protocols are listed in one gate, the three budgets are gates. Nothing CI requires is omitted.
- **Not exercised:** the department page in a browser (no browser script covers the blueprint card; carried from p06).
- **Completion record** written in `07-integration-and-final-verification.md`.
- **R1 → R2 (B2).** `10B-P07-B2-R1-F1`: transport boundary recorded as PASS (log), the memory gates run with Python 3.13
  (PASS), the attribution browser test moved to pre-existing failures with plan 09's record as evidence, the
  attribution extracted service kept as environment with plan 09's evidence; TASK table and completion record
  corrected. `10B-P07-B2-R1-S1` taken: the record states the hold budget's in-gate failure, says the cancel warning
  is not countable in tests, and the Removals release figure goes into the C006 p07 response.

## Phase p07 acceptance

- **Accepted in phase** at `3a2f2ada0b0f2301c410ecf7e9894fa6f11f6222186e7b4372f40f8975fe45d0` (root recomputed
  2026-12-02): B1 `10B-P07-B1-R2` PASS, B2 `10B-P07-B2-R2` PASS; findings `10B-P07-B1-R1-F1` and `10B-P07-B2-R1-F1`
  closed; S1 notes taken or dispositioned. Coordination r26: p07 responses to C005, C006, C007 satisfied.
- **Verification status.** Not fully verified: required gates remain red or unavailable for reasons outside plan 10,
  recorded in "Full gate result" (pre-existing: the Doop prepared-version test, 9 stable clippy lints, the
  attribution browser test; unavailable: Docker images, attribution extracted service, pinned Node package,
  `pg_stat_statements`, Doop's Chrome; not exercised: the department page in a browser).
- **Plan 10** has all seven phases accepted in phase; nothing is committed. Commit waits for the user's word.

## Status

- 2026-12-01: p07 started; records created.
- 2026-12-01: B1 frozen at `4d9712fc0cd1d0e7904c2c6463de29b19f4f2b140bbdab325170f56411022753` (base `964626c3`, exclusion `plan/10-blueprints/phases/p07/docs`); review `10B-P07-B1-R1` requested.
- 2026-12-01: B1 accepted at `fed9f585…` (R2 PASS). B2 next.
- 2026-12-02: B2 R2 PASS; p07 accepted at `3a2f2ada…`.
