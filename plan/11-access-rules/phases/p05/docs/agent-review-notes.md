# 11A-P05 Review Notes

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

---

## 11A-P05-B1-R1

- **Identity:**
  - Review round ID: `11A-P05-B1-R1`
  - Date: 2026-12-04
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: `plan/11-access-rules/phases/p05/docs/TASK.md`, `plan/11-access-rules/phases/p05/docs/REVIEW.md`, `plan/11-access-rules/phases/p05/docs/agent-review-findings.md`
  - Batch and stage: Phase `11A-P05` Batch `11A-P05-B1`, Stage: **Final integration, documentation, carried items & full-suite review** (Batches `05A` & `05B`)
  - Actual reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
  - Phase ID: `11A-P05`
  - Worktree / branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
  - Review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a` (building on accepted `11A-P04` digest `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1`)
  - Artifact digest: `93ee988c70dbb495e162c616272ed9fb5659d9d2d0fb68e815c21fa2d1dafc19` (exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/phases/p05/docs`, `plan/11-access-rules/COORDINATION.md`; preserved untracked file `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`)
  - Plan coordination: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/COORDINATION.md`, revision `9`; applicable plan-wide instructions `r1`; applicable notice `11A-C001 / r1` (targets `p03` and `p05`) verified directly against `docs/blueprints.md` and live tests. Freshness verified before and after review.

- **Coverage and evidence:**
  - **Original requirements & instructions read directly:** `plan/11-access-rules/05-integration-and-final-verification.md`, `plan/11-access-rules/README.md`, `plan/11-access-rules/phases/p03/docs/HANDOFF.md`, `plan/11-access-rules/COORDINATION.md` (r9), `plan/11-access-rules/phases/p05/docs/{TASK,HANDOFF}.md`, `.github/workflows/ci.yml`, and `AGENTS.md`.
  - **Manifest & retained evidence verified:**
    - `snapshot.sh` verified base `2e68653fa10596c9ed36bde81dce037d60a0610a`, digest `93ee988c70dbb495e162c616272ed9fb5659d9d2d0fb68e815c21fa2d1dafc19` (before and after review).
    - `check-evidence.py logs/11A-P05-B1-R1.evidence.json --expect-artifact 93ee988c70dbb495e162c616272ed9fb5659d9d2d0fb68e815c21fa2d1dafc19` passed (`PASS: 3, FAIL: 0, NOT EXERCISED: 1`).
    - Audited retained logs `11A-P05-B1-R1-all-targets-complement.txt`, `11A-P05-B1-R1-check-sh.txt` (gate banners & summary), and `11A-P05-B1-R1-trail.txt` against `.github/workflows/ci.yml` and `TASK.md` / `05-integration-and-final-verification.md`: verified honest accounting of all passed gates (`fmt`, `git diff --check`, `check:css`, plugin tests & guards, frontend protocols, deployment/knowledge/Doop boundary checks, transport/sample/integration boundaries, integration docs, offline compile, clippy 0 warnings, fresh migrations, `sqlx prepare --check -- --all-targets`, 5,691/5,691 lib tests in stock 2048 KiB stack budget, 8/8 `source_modules`, 6/6 `open_bots` bin, 34/34 Playwright Chromium browser protocols including 8/8 `department_workspace_*`, lease & blueprint-hold budgets, 5/5 memory gates, `trail build`) and all locally unavailable CI-only prerequisites + pre-existing `b517cdad` historical p02 R1 evidence hash mismatch (recorded as `NOT EXERCISED`, never claimed as passed).
  - **Full diff inspection across all `11A-P05` changes:**
    - **Production & script fixes:** Inspected `src/adapters/persistence/workflow/channel_reply.rs:413-438` (scoping `binding.run_as_cannot_see_desk` to `channels.kind = 'desk'` so room automation actors stay exempt; verified `bindings.rs` and `schedules.rs` already exempt rooms), `scripts/workflow-sample-boundary.py:90` (strictly allowlisting inert domain value type `crate::entities::access_level::AccessLevel` used by `sample/types.rs:44`), and `src/main.rs:322-327` (all 6 Plan 11 files in `NO_BACKWARD_COMPATIBILITY_NOTES`).
    - **Carried `p03` items & proof-gap tests:** Inspected `request_competing_worker_retries_after_superseded_relay_commit_and_refuses` (`request_relay_tests.rs:493-599`: real `pg_advisory_xact_lock` wait at `lock_provider_keys` → rule removal → deferred trigger `AppError::Superseded` → `retryable` → second pass `dead_letter`, 0 hops, 0 SMTP) and `request_relay_system_send_approval_rechecks_removed_rule_at_publication` (`request_send_tests.rs:126-187` + `action_approval_message_tests.rs`: parks protected cross-unit `message.send`, removes rule, approves decision, resumes, verifies `message.rejected` with 0 destinations). Verified `docs/blueprints.md` `requests` field (`11A-C001`) and retained blueprint `icon` follow-up in `p05/docs/HANDOFF.md`.
    - **Updated pre-04D desk-binding tests:** Inspected `bindings_tests.rs:341-347`, `department_lead_desk_tests.rs:673-685`, and `binding_association_tests.rs:340-353`; all three decisively assert `binding.run_as_cannot_see_desk` while preserving their original security invariants.
    - **Batch `05A` documentation:** Inspected `docs/departments.md` (`## Access rules at a glance` + section references), `docs/agent-authoring.md` (`### Asking another department` + 04F direct rules), `docs/inter_channel_agent_communication.md` (`### Asking another department: refusal codes and ceiling` + 04F direct rules), `docs/workflow-operations.md` (`## Channel calls` `**Levels.**` four ceiling sources + p04 operator/desk/history authority), and `plan/11-access-rules/05-integration-and-final-verification.md`. Verified every documented refusal code against `src/application/workflow/channel_call.rs` and `src/application/app_error.rs` and confirmed no stale pre-Plan-11 restatements remain.
  - **Independent checks executed by Reviewer:**
    1. `python3 scripts/tests/workflow-sample-boundary.py` (6/6 PASS), `python3 scripts/workflow-sample-boundary.py` (PASS), `python3 scripts/check-integration-docs.py` (PASS), `cargo fmt --all -- --check` (PASS), `git diff HEAD --check` (PASS).
    2. Against `openbot_p11p04_mac02_test`: `cargo test --locked --offline --lib -- request_competing_worker_retries_after_superseded_relay_commit_and_refuses request_relay_system_send_approval_rechecks_removed_rule_at_publication room_management_audits_every_change room_membership_competing_add_and_remove_leave_roster_and_grants_agreeing room_binding_actor_is_inherited_and_chosen_only_under_the_run_as_rule blueprint_docs_fields_ blueprint_plan_roundtrip_carries_request_rules binding_configuration_does_not_grant_conversation_view_in_the_tab_form department_lead_desk_refuses_lead_changes_it_cannot_follow workflow_binding_sql_grant_revocation_thread_scope_and_fixed_association` — **11 passed, 0 failed**.

- **Outcome:** **PASS** for Phase `11A-P05` Batch `11A-P05-B1` (Batches `05A` & `05B`, plus all carried `p03` items and notice `11A-C001`) at verified digest `93ee988c70dbb495e162c616272ed9fb5659d9d2d0fb68e815c21fa2d1dafc19`.
  - 0 actionable defects, 0 optional suggestions.
  - Note for final user reporting: the unavailable local CI-only prerequisites (Docker images, `pg_stat_statements`, Node v24 plugin pin, Python `jsonschema`, Linux net-ns scope, `DOOP_TEST_UI_CHROME`, attribution SSO cookie fixture) and the pre-existing `b517cdad` historical `p02` R1 evidence hash mismatch remain explicitly recorded as `NOT EXERCISED` / unavailable for CI and user visibility per `05-integration-and-final-verification.md` and `AGENTS.md`.

- **Process and instruction feedback:**
  - Running the full `scripts/check.sh` gate in `11A-P05` proved its value immediately: it caught the subtle room regression in `channel_reply.rs:selected_on`, the `AccessLevel` sample-boundary omission from p03, 5 clippy lints, and 3 pre-04D desk-binding tests, all cleanly resolved and verified with honest CI-parity reporting. No workflow or instruction changes needed.
