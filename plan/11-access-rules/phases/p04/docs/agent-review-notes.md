# 11A-P04 Review Notes

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

---

## 11A-P04-D1-R1

- **Identity:**
  - Review round ID: `11A-P04-D1-R1`
  - Date: 2026-12-03
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: `plan/11-access-rules/phases/p04/docs/TASK.md`, `plan/11-access-rules/phases/p04/docs/REVIEW.md`, `plan/11-access-rules/phases/p04/docs/agent-review-findings.md`
  - Batch and stage: Batch `11A-P04-B1`, Stage: **Architecture gate** (`11A-P04-D1` revision 1)
  - Actual reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
  - Phase ID: `11A-P04`
  - Worktree / branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
  - Phase start / review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a`
  - Artifact digest: `78850b85973a0b6944ea155ef4a071bb1f458cd7c14cd513e9288c2931bdae7e` (exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`; preserved pre-existing untracked file `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`)
  - Gated decisions reviewed: `11A-P04-D1` revision 1 (D1.1–D1.6 covering batches 04A–04F)
  - Plan coordination: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/COORDINATION.md`, revision 7; applicable plan-wide instructions `r1`; applicable notices targeting `p04`: none (`11A-C001 / r1` targets `p03` [satisfied] and `p05` [pending]); retained immutable evidence: `logs/11A-P04-D1-r1-coordination.md`. Freshness verified both before review and before returning (digest and coordination revision 7 unchanged).

- **Coverage and evidence:**
  - **Requirements & instructions read directly:** `plan/11-access-rules/README.md` (Decisions, Proposals 1–8, Rulings on proposals 2–8), `plan/11-access-rules/04-authority-corrections.md`, `plan/11-access-rules/phases/p03/docs/HANDOFF.md`, `plan/11-access-rules/COORDINATION.md`, `AGENTS.md`, `src/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/http/AGENTS.md`, and `docs/departments.md` (L250–560).
  - **Exhaustive codebase & SQL audits performed (inspection only; no tests/DB mutations executed at architecture gate):**
    - **D1.1 (04A):** Exhaustively verified all `authorize_company` / `authorize_company_with_locks` callers via `trail grep` and `grep -rn` (all 25 production call sites across 15 groups accounted for). Inspected `workflow/authority.rs`, `workflow/controls.rs`, `workflow/escalation_commands.rs`, `workflow/management.rs`, `workflow/association.rs`, `application/workflow/authorization.rs`, `application/workflow/service.rs`, `workflow/action_reconciliation/{mod.rs,settlement.rs,resources.rs}`, `application/workflow/actions/reconciliation/service.rs`, `workflow/agent_history_views/mod.rs`, `workflow/message.rs`, `workflow/message_receipts.rs`, `workflow/channel_reply_delivery.rs`, `workflow/escalation_assignment.rs`, `notification/agent_notice_route.rs`, `workflow/escalation_tools.rs`, `workflow/resources.rs`, `workflow/jev.rs`, `workflow/jev_authorization.rs`, `workflow/workflow_tools.rs`, `workflow/provisioning.rs`, `memory/tenants.rs`, `local_agents/mod.rs`, `workflow/local_agents/{mod.rs,delivery.rs}`, `model_usage/report.rs`, `thread_activity.rs`, and HTTP/UI routes (`routes/workflows/{mod.rs,bindings.rs,board.rs,history.rs,reconciliations.rs}`, `routes/workflows/ui/{mod.rs,runs/mod.rs,runs/controls.rs,runs/history.rs}`). Challenged upstream gates, lock ordering, and SQL twin `workflow_escalation_agent_eligible`.
    - **D1.2 (04B):** Inspected `unit_budgets.rs`, `use_cases/department.rs` (`DepartmentCapabilities`), `http/pages/company_departments.rs`, `http/pages/department_workspace/mod.rs`, `http/routes/ui_departments.rs`, and `blueprint_apply/units.rs` references. Verified lock order and archived-unit error precedence.
    - **D1.3 (04C):** Exhaustively grepped `resource_default_unit`, `workflow_creating_department`, `creating_department_on`, `default_resource_unit`, and `unit_reaches`. Inspected SQL definitions in `migrations/20260817000000_init_schema.sql` (`resource_default_unit`, `workflow_creating_department`, `unit_reaches`), `knowledge/permissions.rs`, `administration.rs`, `workflow/definitions.rs`, `workflow/authoring_reads.rs` (`DEFINITION_REACH`), and `unit_resources.rs` (`check_definition_reach_on`).
    - **D1.4 (04D):** Inspected `workflow/bindings.rs`, `workflow/schedules.rs`, `workflow/channel_reply.rs`, `workflow/provisioning_department.rs`, `workflow/provisioning_blueprint.rs`, `workflow/provisioning_native.rs`, `workflow/provisioning_room.rs`, `blueprint_apply/bindings.rs`, `department/lifecycle.rs`, and `channel.rs` (`insert_channel_row_on`). Challenged provisioning/blueprint interactions with `binding.run_as_cannot_see_desk`.
    - **D1.5 (04E):** Inspected `workflow/authoring_reads.rs` (`binding_options`), `routes/workflows/ui/authoring/{bindings.rs,reviewer_picker.rs}`, `routes/workflows/ui/runs/mod.rs`, `routes/ui_schedules.rs`, and `use_cases/channel.rs` (`list_managed_channels`). Verified `ui_schedules.rs` already uses `list_managed_channels` and `authoring_reads.rs:415` is the leaking desk picker.
    - **D1.6 (04F):** Exhaustively grepped `direct_viewer_access`, `direct_access`, `principal_direct_can_view`, `principal_direct_can_participate`, `workflow_escalation_agent_eligible`, `notification_target_can_view`, `workflow_follow_reviewer_eligible`, `request_allowance`, and `thread_principals`. Inspected SQL in `migrations/20260817000000_init_schema.sql` (L1053–1080, L16426–16463, L17483–17535, L17834–17847, L19067–19083, L19256–19273, L20087–20101, L20546–20562), `domain/entities/participant.rs`, `persistence/participant.rs`, `use_cases/thread/{mod.rs,inbox.rs,reads.rs,ingest/routing.rs}`, `persistence/thread/{mod.rs,inbound_target.rs,internal_note.rs,relay.rs}`, `workflow/{admission.rs,admission_source.rs,agent_preparation.rs,message.rs,local_agents/mod.rs,jev_authorization.rs,decisions.rs,escalation_decisions.rs,channel_reply.rs}`, `attention.rs`, `run_counts.rs`, `delivery/read.rs`, and `view_visibility.rs`.
  - **Contract impact & acceptance mapping checked:** Reviewed `TASK.md` sections `Contract impact` and `Acceptance mapping (verification plan)`. All promised checks are currently `Pending` (not exercised; architecture gate only). Mismatches between Contract Impact claims and actual callers/SQL twins are logged as findings below.
  - **Checks run:** `snapshot.sh` (twice, start and end) and `git branch --show-current && git rev-parse HEAD` — read-only checks only; no compilation or DB tests executed (pre-implementation architecture gate).

- **Outcome:** **CHANGES REQUIRED** on decision revision `11A-P04-D1` revision 1.
  - **Actionable defects (7):**
    - `11A-P04-D1-F1` (High — D1.1 upper gates `controllable_run`, `ui.company`, `ReconciliationService::reconcile_on`, and `resources.rs:83` messaging inspection)
    - `11A-P04-D1-F2` (High — D1.1 #6 / D1.6 SQL twin `public.workflow_escalation_agent_eligible`)
    - `11A-P04-D1-F3` (High — D1.6 runtime execution on agent direct threads under non-owner `run_as`, SQL/Rust `principal_direct_can_view` consumers, and `inbox.rs:177`/`reads.rs` mismatches)
    - `11A-P04-D1-F4` (Medium-High — D1.6 `writable_address_directory` + `direct_access` drift and unsettled owner-write standing)
    - `11A-P04-D1-F5` (Medium-High — D1.4 interactions with `provisioning_department.rs`, `blueprint_apply`, `provisioning.rs`, `set_enabled_on`, and `channel_reply::selected_on`)
    - `11A-P04-D1-F6` (Medium — D1.3 unspecified behavior when `default_unit` returns `NULL` for workflow definition creation)
    - `11A-P04-D1-F7` (Low — D1.2 missing `DepartmentCapabilities::manages_budgets` update in `department_workspace/mod.rs:255`)
  - **Optional suggestions (1):**
    - `11A-P04-D1-F8` (Low — D1.5 room filter note & D1.1 header caller count typo)

- **Process and instruction feedback:**
  - **Gate necessity & batch sizing:** Holding a single pre-implementation architecture gate for all six decisions (04A–04F) was strongly justified and high-value: it caught seven real cross-layer/SQL-twin defects (including three High-severity regressions that would have broken HTTP run control, DB escalation triggers, and direct-address agent tool execution) before a single source line was edited.
  - **Author record observation:** Three decision sections in `TASK.md` contained inline `"wait: check ..."` / question-mark placeholders (L123, L140, L175). Candidate instruction (scope: `implement-neon-reviewed-2-4` author gate preparation): *Resolve all open `"wait: check"` or question-mark design items against the actual codebase and record explicit consumer dispositions for every SQL/Rust twin before submitting an architecture gate.* Evidence: `11A-P04-D1-F2`, `11A-P04-D1-F3`, `11A-P04-D1-F4`, `11A-P04-D1-F5`.

---

## 11A-P04-D1-R2

- **Identity:**
  - Review round ID: `11A-P04-D1-R2`
  - Date: 2026-12-03
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: `plan/11-access-rules/phases/p04/docs/TASK.md`, `plan/11-access-rules/phases/p04/docs/REVIEW.md`, `plan/11-access-rules/phases/p04/docs/agent-review-findings.md`
  - Batch and stage: Batch `11A-P04-B1`, Stage: **Architecture gate recheck** (`11A-P04-D1` revision 2)
  - Actual reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
  - Phase ID: `11A-P04`
  - Worktree / branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
  - Phase start / review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a`
  - Artifact digest: `78850b85973a0b6944ea155ef4a071bb1f458cd7c14cd513e9288c2931bdae7e` (exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`)
  - Gated decisions reviewed: `11A-P04-D1` revision 2 (preserving revision 1 as historical record in `TASK.md`)
  - Plan coordination: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/COORDINATION.md`, revision 7; applicable plan-wide instructions `r1`; applicable notices targeting `p04`: none (`11A-C001 / r1` targets `p03` [satisfied] and `p05` [pending]); retained immutable evidence: `logs/11A-P04-D1-r1-coordination.md`. Freshness verified before and after recheck.

- **Coverage and evidence:**
  - Reused unaffected codebase/SQL evidence from `11A-P04-D1-R1` (baseline commit and digest unchanged).
  - Verified every amendment in `TASK.md` `Architecture gate 11A-P04-D1 (revision 2 — delta on revision 1)` and updated `Contract impact` table against `11A-P04-D1-F1`–`F8` and actual code (`notification.rs:355-395`, `notification/projection.rs:195-235`, `notification` `source_kind` values, plus `R1` audited files).
  - Confirmed revision 1 text was preserved verbatim beneath revision 2 in `TASK.md`.
  - **Checks run:** `snapshot.sh` (start and end) and `COORDINATION.md` revision check (inspection-only architecture gate; promised tests in `Acceptance mapping` remain `Pending` and will be verified at batch review `11A-P04-B1`).

- **Outcome:** **PASS** for decision revision `11A-P04-D1` revision 2 at baseline digest `78850b85973a0b6944ea155ef4a071bb1f458cd7c14cd513e9288c2931bdae7e`.
  - All actionable defects (`11A-P04-D1-F1`–`F7`) and optional suggestion (`11A-P04-D1-F8`) are verified **Fixed / Resolved** in `agent-review-findings.md`. No acceptance-blocking defects remain.
  - **Non-blocking implementation precision note:** In D1.6 #2 (`public.notification_source_thread_id`), match the actual stored `notifications.source_kind` values `'decision_reviewer'` and `'decision_information'` (rather than `'decision'`), alongside `'escalation_notice'` and `'delivery'` (verified in `src/adapters/persistence/notification/` and `init_schema.sql:17821`).

- **Process and instruction feedback:**
  - Recheck was fast, targeted, and clean: one revision resolved all seven actionable defects with explicit consumer dispositions and no remaining open placeholders. No additional instruction changes beyond `11A-P04-D1-R1`.


---

## 11A-P04-B1-R1

- **Identity:**
  - Review round ID: `11A-P04-B1-R1`
  - Date: 2026-12-04
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: `plan/11-access-rules/phases/p04/docs/TASK.md`, `plan/11-access-rules/phases/p04/docs/REVIEW.md`, `plan/11-access-rules/phases/p04/docs/agent-review-findings.md`
  - Batch and stage: Batch `11A-P04-B1`, Stage: **Batch implementation review** (04A–04F)
  - Actual reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
  - Phase ID: `11A-P04`
  - Worktree / branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
  - Phase start / review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a`
  - Artifact digest: `bf83fa61edf9c0d0bd4df13d70da655fdd9c608c0cc2d68fe156ee70b781c631` (exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`; preserved pre-existing untracked file `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`)
  - Gated decision checked against: `11A-P04-D1` revision 2 (PASSED in `11A-P04-D1-R2`)
  - Plan coordination: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/COORDINATION.md`, revision 7; applicable plan-wide instructions `r1`; applicable notices targeting `p04`: none (`11A-C001 / r1` targets `p03` [satisfied] and `p05` [pending]); pinned extract `logs/11A-P04-D1-r1-coordination.md`. Freshness verified before and after review (digest and coordination revision 7 unchanged).

- **Coverage and evidence:**
  - **Requirements & instructions verified directly:** `plan/11-access-rules/README.md` (Decisions, Proposals 3–8, Rulings on proposals 2–8), `plan/11-access-rules/04-authority-corrections.md`, `plan/11-access-rules/phases/p04/docs/TASK.md` (`11A-P04-D1` rev 2, Contract impact, Acceptance mapping, itemized pre-p04 tests), `AGENTS.md`, and `src/adapters/persistence/AGENTS.md`.
  - **Manifest & retained evidence verified:**
    - `snapshot.sh` verified base `2e68653fa10596c9ed36bde81dce037d60a0610a`, digest `bf83fa61edf9c0d0bd4df13d70da655fdd9c608c0cc2d68fe156ee70b781c631` (exact match before and after review).
    - `check-evidence.py logs/11A-P04-B1-R1.evidence.json --expect-artifact bf83fa61edf9c0d0bd4df13d70da655fdd9c608c0cc2d68fe156ee70b781c631` passed (`PASS: 5, FAIL: 0, NOT EXERCISED: 0`).
    - Inspected retained logs `11A-P04-B1-R1-{list,tests,sqlx}.txt`.
  - **Full diff & codebase inspection across all six batches (04A–04F):**
    - **SQL (`migrations/20260817000000_init_schema.sql`) & Docs (`docs/departments.md`, `docs/custom_tools.md`):** Inspected full diff (`default_unit`, `principal_direct_can_view`, `direct_thread_can_view`, `principal_direct_can_participate`, `direct_inbox_can_open`, `notification_target_can_view`, `notification_source_thread_id`, `workflow_follow_reviewer_eligible`, `workflow_escalation_person_eligible`, `workflow_escalation_agent_eligible`, removal of `resource_default_unit` and `workflow_creating_department`). Verified SQL `AS` aliasing and zero leftover occurrences of removed SQL functions.
    - **04A:** Inspected all 15 caller groups (25 sites) of `authorize_company` (`grep -rn` confirmed only `model_usage/report.rs:86` retains `authorize_company`), `authority.rs`, `controls.rs`, `escalation_commands.rs`, `management.rs`, `action_reconciliation/{mod,settlement}.rs`, `agent_history_views/mod.rs`, `message.rs`, `message_receipts.rs`, `escalation_assignment.rs`, `notification/agent_notice_route.rs`, `escalation_tools.rs`, `resources.rs`, `workflow/service.rs`, `reconciliation/service.rs`, and HTTP/UI routes (`routes/workflows/{bindings,ui/runs/controls,ui/runs/history}.rs`, `ui/mod.rs`, `ui/runs/mod.rs`). Verified `run_control_authority_tests.rs` and `escalation_agent_guard_tests.rs`.
    - **04B:** Inspected `unit_budgets.rs`, `use_cases/department.rs`, `pages/company_departments.rs`, `pages/department_workspace/{mod,detail}.rs`, `application/blueprint/{mod,operation,plan/mod,plan/units,preview}.rs`, `provisioning_blueprint_tools.rs`, `unit_budget_tests.rs`, `ui_departments_tests.rs`, `department_workspace_tests.rs`, and `blueprint_apply_tests.rs`. Verified `Authority::CompanyAdmin` matches `unit_budgets::authorize_on` and `unit_management_role` precedence (`owner`/`admin` before `lead`).
    - **04C:** Inspected `administration.rs`, `knowledge/permissions.rs`, `workflow/http.rs`, `unit_resources.rs`, `workflow/authoring_reads.rs`, `department_unit_head_tests.rs`, `knowledge/scope_tests.rs`, `unit_resources_tests.rs`. Verified `default_unit IS NOT NULL` guard on `DefinitionCreation` prevents `NULL` → Root misinterpretation.
    - **04D:** Inspected `workflow/bindings.rs`, `workflow/provisioning_department.rs`, `workflow/channel_reply.rs`, `workflow/schedules.rs`, `workflow/association.rs`, `company_level_authority.rs`, `user_lifecycle.rs`, `blueprint_apply/{mod,bindings}.rs`, `delegated_binding_management_tests.rs`, `channel_reply_binding_integrity_tests.rs`, `blueprint_binding_tests.rs`, and `delegated_administration_*_tests.rs`. Identified lock-order inversion `11A-P04-B1-F2`.
    - **04E:** Inspected `workflow/authoring_reads.rs::binding_options` and `http_tests.rs` (`picker_scope_`). Confirmed `desk.kind = 'desk'` + `unit_management_role` filter while keeping people company-wide.
    - **04F:** Inspected `domain/entities/participant.rs`, `persistence/participant.rs`, `workflow/{association,authorization,agent_preparation,decisions,message,local_agents/mod,jev_authorization}.rs`, `thread/{mod,internal_note}.rs`, `use_cases/thread/{mod,inbox,reads,ingest/routing}.rs`, `attention.rs`, `notification.rs`, `notification/{projection,reviewer_notice,escalation_notice,direct_message,room_mention}.rs`, `delivery/read.rs`, `view_visibility.rs`, `run_counts.rs`, and `address_tests/{direct,ingress}.rs`. Verified all `require_readable_inbox` vs `require_readable_thread` call sites. Identified SQL defect `11A-P04-B1-F1`.
  - **Independent checks executed by Reviewer against phase-owned DB `openbot_p11p04_mac02_test`:**
    1. `cargo test --locked --offline --test source_modules` — **8 passed, 0 failed**.
    2. `cargo test --locked --offline --lib -- run_control_ unit_budget_authority_ default_unit_ binding_run_as_view_ picker_scope_ agent_thread_view_ request_person_` — **11 passed, 0 failed**.
    3. Cross-subsystem regression check (`blueprint_apply_authorization`, `blueprint_binding_authorization`, `channel_reply_binding_separates`, `delegated_admin_binding_service`, `delegated_admin_agent_lead_transitions`, `delegated_admin_native_department_reply`, `direct_thread_agent_policy`, `workflow_escalation_decision_admission_refusal`, `workflow_action_reconciliation_denial`) — **11 passed, 0 failed**.

- **Outcome:** **FAIL (CHANGES REQUIRED)** at digest `bf83fa61edf9c0d0bd4df13d70da655fdd9c608c0cc2d68fe156ee70b781c631`.
  - **Actionable defects (2):**
    - `11A-P04-B1-F1` (**High**, 04F): `public.notification_source_thread_id` joins `workflow_decisions` directly instead of `workflow_reviewer_notices` / `workflow_decision_information_notices` (returning `NULL` for all decision notifications and hiding/withdrawing them on agent direct threads for non-owner participants), omits delivery inbox/thread matching on `'delivery'`, and queries `thread_messages` instead of `room_message_addressees` on `'room_mention'`.
    - `11A-P04-B1-F2` (**High**, 04D): `bindings.rs::check_run_as`, `schedules.rs::{create,update,set_enabled}`, and `blueprint_apply` invoke `association::authorize_association(..., run_as, desk)` (`FOR SHARE OF access_grant, account` on `users(run_as)`) after locking `companies FOR NO KEY UPDATE` without pre-locking `run_as` in `users ORDER BY id FOR SHARE` when `run_as != actor`, creating an AB/BA deadlock risk against `user_lifecycle::lock_account_on`.
  - **Optional suggestions (0):** None.
  - All other aspects of 04A, 04B, 04C, 04E, and the rest of 04D/04F are clean, well-tested, and faithfully aligned with `04-authority-corrections.md` and `11A-P04-D1` rev 2.

- **Process and instruction feedback:**
  - Batching all six corrections (04A–04F) into one reviewable batch `11A-P04-B1` after the architecture gate kept implementation cohesive and review efficient. Independent SQL-to-caller verification caught two real High-severity bugs that the focused test suite did not exercise (`notification_source_thread_id` key mismatch and `run_as != actor` lock inversion). No workflow or AGENTS.md instruction changes needed beyond existing persistence/concurrency rules.


---

## 11A-P04-B1-R2

- **Identity:**
  - Review round ID: `11A-P04-B1-R2`
  - Date: 2026-12-04
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: `plan/11-access-rules/phases/p04/docs/TASK.md`, `plan/11-access-rules/phases/p04/docs/REVIEW.md`, `plan/11-access-rules/phases/p04/docs/agent-review-findings.md`
  - Batch and stage: Batch `11A-P04-B1`, Stage: **Batch implementation review recheck** (`11A-P04-B1-F1`, `11A-P04-B1-F2`)
  - Actual reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
  - Phase ID: `11A-P04`
  - Worktree / branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
  - Phase start / review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a`
  - Artifact digest: `08e395e805a8b2b96878f88a0bb4a19b0ded17cc9b53991449bcd930461b7c72` (exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`)
  - Gated decision checked against: `11A-P04-D1` revision 2
  - Plan coordination: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/COORDINATION.md`, revision 7; applicable plan-wide instructions `r1`; applicable notices targeting `p04`: none. Freshness verified before and after recheck.

- **Coverage and evidence:**
  - Reused unaffected inspection evidence from `11A-P04-B1-R1` for unchanged 04A/04B/04C/04E files.
  - Verified R2 snapshot digest `08e395e805a8b2b96878f88a0bb4a19b0ded17cc9b53991449bcd930461b7c72` and evidence manifest `logs/11A-P04-B1-R2.evidence.json` (`check-evidence.py`: valid, `PASS: 6, FAIL: 0, NOT EXERCISED: 0`).
  - **Inspected `11A-P04-B1-F1` fix in full:**
    - `migrations/20260817000000_init_schema.sql:20635-20704` (`public.notification_source_thread_id`): verified all 6 `source_kind` branches (`delivery` with `workflow_message_destinations`/`channel_reply_decisions`+`channel_reply_contexts` + inbox-scoped `thread_messages` fallback and `LIMIT 1`; `decision_reviewer` via `workflow_reviewer_notices`; `decision_information` via `workflow_decision_information_notices`; `escalation_notice`; `direct_message`; `room_mention` via `room_message_addressees`), explicit `AS` aliases, and checked `withdraw_unauthorized_notifications` (`init_schema.sql:1961-1978`, channel-only) + `notification_membership_recheck` trigger (`init_schema.sql:21454-21455`). Production SQL is clean.
    - Inspected `follow_reviewer_tests.rs:399-869` and `escalation_agent_guard_tests.rs:515-545`. Identified two false-green assertions in `follow_reviewer_tests.rs:571-618` (logged as `11A-P04-B1-F3`).
  - **Inspected `11A-P04-B1-F2` fix in full:**
    - `company_level_authority.rs:112-145` (`start_with_accounts`), `workflow/management.rs:26-43` (`begin_with_accounts`), `workflow/bindings.rs:30-42` (`save_binding`), `workflow/schedules.rs:503-645` (`begin_with_binding_run_as`, `begin_with_schedule_run_as`, `create`, `update`, `set_enabled`), `department.rs:258-280` (`begin_department_write_with_accounts`), `blueprint_apply/mod.rs:64-120` (`run_as_accounts_on`, `PostgresBlueprintApply::apply`), `workflow/action_account_hints.rs:77-235, 515-583` (`blueprint_run_as_hint_on` + post-lock re-verification), `provisioning_blueprint_tools.rs:560-621`, and exhaustively audited all `save_binding_on` and `apply_on` callers.
    - Verified competing-claimant test `binding_run_as_view_competing_run_as_user_lock_precedes_company` (`delegated_binding_management_tests.rs:514-643`): genuinely holds `users(run_as) FOR UPDATE` (`run_as != actor`), waits via `wait_until_backends_are_blocked`, and proves `companies FOR NO KEY UPDATE` succeeds without deadlock for both `save_binding` and `SchedulePersistence::set_enabled(..., true)`.
  - **Independent checks executed by Reviewer against `openbot_p11p04_mac02_test`:**
    - `cargo test --locked --offline --lib -- agent_thread_view_notification_source_thread_id_and_decision_notifications binding_run_as_view_competing_run_as_user_lock_precedes_company run_control_escalation_agent_eligible_sql_matches_rust_for_unit_manager_run_as blueprint_apply_authorization blueprint_binding_authorization` — **7 passed, 0 failed**.

- **Outcome:** **FAIL (CHANGES REQUIRED)** at digest `08e395e805a8b2b96878f88a0bb4a19b0ded17cc9b53991449bcd930461b7c72`.
  - **Resolved from R1:** `11A-P04-B1-F1` (production SQL fixed) and `11A-P04-B1-F2` (lock-order fix & competing-claimant test verified).
  - **New actionable defect (1):**
    - `11A-P04-B1-F3` (**Medium**, Verification / False-green test assertions in `follow_reviewer_tests.rs:571-618`): swapped `$3`/`$4` args on `notification_target_can_view` and `add_member` INSERT that never fires `notification_membership_recheck` on `member` or `informed_member`.
  - **Optional suggestions (0):** None.

- **Process and instruction feedback:**
  - Both production fixes (`F1` SQL and `F2` lock-order + competing-claimant test) are clean and well-engineered. Reading the new test body line-by-line caught two false-green assertions (`F3`) that only take a tiny test-only edit to make decisive. No new instruction changes needed.


---

## 11A-P04-B1-R3

- **Identity:**
  - Review round ID: `11A-P04-B1-R3`
  - Date: 2026-12-04
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: `plan/11-access-rules/phases/p04/docs/TASK.md`, `plan/11-access-rules/phases/p04/docs/REVIEW.md`, `plan/11-access-rules/phases/p04/docs/agent-review-findings.md`
  - Batch and stage: Batch `11A-P04-B1`, Stage: **Batch implementation review recheck** (`11A-P04-B1-F3`)
  - Actual reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`, conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`)
  - Phase ID: `11A-P04`
  - Worktree / branch: `/Users/mac02/orca/workspaces/openbot/plan08_ph1` / `plan08_ph1`
  - Phase start / review base / HEAD: `2e68653fa10596c9ed36bde81dce037d60a0610a`
  - Artifact digest: `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1` (exclusions: `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`)
  - Gated decision checked against: `11A-P04-D1` revision 2
  - Plan coordination: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/COORDINATION.md`, revision 7; applicable plan-wide instructions `r1`; applicable notices targeting `p04`: none. Freshness verified before and after recheck.

- **Coverage and evidence:**
  - Reused unaffected inspection and test evidence from `11A-P04-B1-R1` and `11A-P04-B1-R2` (zero production SQL or Rust files changed since R2; only `follow_reviewer_tests.rs` updated).
  - Verified R3 snapshot digest `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1` and evidence manifest `logs/11A-P04-B1-R3.evidence.json` (`check-evidence.py`: valid, `PASS: 3, FAIL: 0, NOT EXERCISED: 0`).
  - Inspected `src/adapters/persistence/workflow/follow_reviewer_tests.rs:565-735`: confirmed exact `(tenant, NULL, target, thread, viewer)` parameter binding on `notification_target_can_view` (`false` for non-participant admin, `true` for both non-owner participants), genuine `UPDATE department_members SET access_level = access_level` trigger firing on `[member, informed_member]` (`rows_affected() == 2`), active retention of both `decision_reviewer` and `decision_information`, and negative control proving removal from `thread_principals` causes `notification_recheck_membership` to transition `decision_information` to `'withdrawn'`.
  - **Independent check executed by Reviewer against `openbot_p11p04_mac02_test`:**
    - `cargo test --locked --offline --lib -- agent_thread_view_notification_source_thread_id_and_decision_notifications` — **1 passed, 0 failed**.

- **Outcome:** **PASS** for Batch `11A-P04-B1` (batches `04A`–`04F`, against `11A-P04-D1` revision 2) at verified digest `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1`.
  - All actionable findings (`11A-P04-B1-F1`, `11A-P04-B1-F2`, `11A-P04-B1-F3`) are verified **Fixed / Resolved**. Zero open findings remain.

- **Process and instruction feedback:**
  - Three-round review (`R1` → `R2` → `R3`) caught and cleanly resolved two High-severity production defects (`notification_source_thread_id` SQL key/inbox bugs and `run_as != actor` `users -> companies` lock-order inversion) plus one Medium false-green test bug, ending with decisive DB-backed regression and competing-claimant proof across all six batches `04A`–`04F`. No new instruction changes needed.
