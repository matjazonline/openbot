# 11A-P04 — Authority corrections

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Phase metadata

- **Phase ID.** `11A-P04` (`plan/11-access-rules/04-authority-corrections.md`, batches 04A–04F)
- **Workflow.** `implement-neon-reviewed-2-4`
- **Record root.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/phases/p04/docs/`
- **Roles & actual settings.**
  - Root = Author (A): Gemini 4 Neon (High), conversation `6a21cbca-1662-469c-b4a4-8c64e563e096`
  - Reviewer (B): Gemini 4 Neon (High) via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`), conversation `b2193af6-0aec-4cc2-b353-6ca09a6b8569`
  - Context handling: Antigravity host-default auto-compaction (75% override unavailable; durable checkpoints maintained)
- **Worktree & git.**
  - Worktree: `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`
  - Starting commit / review base: `2e68653f` (`Merge main into plan08_ph1: Departments workspace with plans 09-11`, containing Plan 11 p01–p03 commit `b517cdad` + `origin/main` `bc7696ed`)
  - Preserved pre-existing untracked work (do not commit or modify): `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md` (user chose not to commit it; recorded in p03 HANDOFF)
- **Prerequisites.**
  - Plan 11 p01 accepted (`0edf5d38…`), p02 accepted (`ef7d0ba0…`), p03 accepted (`1a89331e…`), committed in `b517cdad` and merged in `2e68653f`
  - User rulings on proposals 2–8 (2026-12-02, `plan/11-access-rules/README.md` L106–L109): proposals 3, 4, 5, 6, 8 confirmed as written; proposal 7 confirmed for desks only (people pickers stay company-wide; 04E implements item 1 only)
- **Plan coordination.**
  - Authority: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/11-access-rules/COORDINATION.md`
  - Last checked revision: 7 (2026-12-03); pinned extract: `logs/11A-P04-D1-r1-coordination.md`
  - Applicable notices: None targeting p04 (`11A-C001` r1 targets p03 and p05)
- **Resources (phase-owned).**
  - Fresh test DB (allocated for p04 after init-migration edits): `openbot_p11p04_mac02_test`
  - Fresh SQLx prepare DB (disposable, if needed for `cargo sqlx prepare`): `openbot_p11p04sqlx_mac02`
  - Build cache: default workspace `target/` (no concurrent phases running in this worktree)
  - Do not run `scripts/reset-db.sh` against shared/dev DBs (`openbot_p09p01_mac02`).
- **Status.** `in review: 11A-P04-B1-R1` (`11A-P04-D1` PASSED in `11A-P04-D1-R2`; implementation batch `11A-P04-B1` frozen at digest `bf83fa61edf9c0d0bd4df13d70da655fdd9c608c0cc2d68fe156ee70b781c631`)

## Batch structure

- **Single implementation batch `11A-P04-B1`** covering all six independent corrections 04A–04F, preceded by one architecture gate `11A-P04-D1` because 04A–04F modify shared SQL functions in `migrations/20260817000000_init_schema.sql` and cross-subsystem authorization boundaries (workflow controls, `authorize_company` callers, spend caps, default unit, binding/schedule run-as view, desk pickers, and direct thread access).

---

## Architecture gate `11A-P04-D1` (revision 2 — delta on revision 1)

Revision 2 (2026-12-03) resolves every finding (`11A-P04-D1-F1`–`F7` actionable, plus optional `F8`) from `11A-P04-D1-R1`. Revision 1 below stands except where this section amends or replaces it.

### D1.1 amendments (resolves `F1`, `F2`, `F8`)

1. **Header count (`F8`):** The `authorize_company` audit covers all **15 caller groups (25 production call sites)** of `authorize_company` / `authorize_company_with_locks`.
2. **Upstream gates above unit-scoped run control, reconciliation, and history (`F1`):**
   - `src/adapters/http/routes/workflows/bindings.rs:696-711` (`controllable_run`, backing both JSON `/api/.../cancel`, `/retry` and UI `/ui/workflow-runs/{run}/cancel`, `/retry`): replace `authorize(engine, company, actor, RelatedAssociation::Company)` (`ManagementTarget::Root`) with `engine.authorization().authorize(company, actor, RelatedAssociation::Company, WorkflowOperation::ListManaged)` (`ManagementTarget::AnyUnit`), and check `engine.authorization().authorize(company, actor, summary.association, WorkflowOperation::Cancel)` (unit management + desk/thread view, or Root for company-scoped runs).
   - `src/adapters/http/routes/workflows/ui/runs/controls.rs:64,90,117,185` (`cancel`, `retry`, `rerun`, `reconcile`) and `src/adapters/http/routes/workflows/ui/runs/history.rs:17` (`history`): replace `ui.company(query.company_id)` (owner/admin only) with `ui.unit_company(query.company_id)` (any unit manager); each handler then enforces its per-run unit management + view check. Company-wide run listing views (`workspace`, `list`, `board`, `events`, `inspectable_runs`, team work in `attention.rs`) remain with company administration (`ui.company(...)` / `administers_company()`) per 04A.3.
   - `src/application/workflow/actions/reconciliation/service.rs:100-107` (`reconcile_on`): replace the initial `RelatedAssociation::Company` + `WorkflowOperation::Reconcile` preflight (`ManagementTarget::Root`) with `RelatedAssociation::Company` + `WorkflowOperation::ListManaged` (`ManagementTarget::AnyUnit`), followed by `self.persistence.association(command)` and `self.authorization.authorize(..., association, WorkflowOperation::Reconcile)`.
   - `src/adapters/persistence/workflow/resources.rs:63-87` (`authorize_use_on`, replaces D1.1 #15): split into three explicit cases:
     1. HTTP or MCP connection (`workflow_http_connections` / `company_mcp_connections`): `authorize_person_with_locks` (any company member; reach checked per unit).
     2. Built-in messaging resource (`id == company.as_uuid()`): `authorize_person_with_locks` + `management_role_on(..., ManagementTarget::AnyUnit)` (any unit manager may inspect built-in messaging readiness during reconciliation of their unit's run; per-run unit management + view is enforced by `action_reconciliation::snapshot` and `message::lock_resource`).
     3. Everything else (TypeSafe / JEV connections in `company_typesafe_connections`): `authorize_company_admin` (owner or root admin only, matching D1.1 #13).
3. **SQL twin `public.workflow_escalation_agent_eligible` (`F2`):**
   - Update `migrations/20260817000000_init_schema.sql:19256-19273` in lockstep with `workflow/escalation_assignment.rs::reassign_on` and `notification/agent_notice_route.rs::eligible_on`:
     - Replace `member.role IN ('owner','admin')` with `public.agent_management_role(actor.user_id, checked_company, route.agent_id) IS NOT NULL`.
     - Remove `AND public.principal_direct_can_view(checked_company, route.principal_id, actor.id)` on the agent's own direct inbox.
     - Keep `(member.role = 'owner') = (company.user_id = actor.user_id)`.
     - Pass `COALESCE(run.thread_id, refusal.thread_id)` into `public.notification_target_can_view(...)` (see D1.6 amendment below) for source-case visibility.
   - Add a DB-backed test proving Rust `eligible_on`/`reassign_on` and SQL `workflow_escalation_agent_eligible` agree for owner, root admin, and unit-manager `run_as`.

### D1.2 amendment (resolves `F7`)

- Update `src/adapters/http/pages/department_workspace/mod.rs:253-256` settings menu: keep `"Configure desks"` gated on `!department.is_archived() && capabilities.manages(id)`, and gate `"Spend caps"` on `capabilities.manages_budgets(department)` so a unit's own head or root lead is not offered a `"Spend caps"` settings link they cannot save.

### D1.3 amendment (resolves `F6`)

- **Disposition when `public.default_unit` returns `NULL` for workflow definitions:** No new unit-choice UI/API field is added to workflow definition creation in 04C (per 04C item 3: *"`docs/departments.md` says the unit is chosen at creation. Say what the code does."*). Knowledge and resources already have a unit picker in their forms ("the form asks" when `default_unit` returns `NULL`). For workflow definitions, `managing_department_id` is assigned solely from `public.default_unit(actor, company)`:
  - When `default_unit` returns `NULL` (e.g., a delegated manager who heads two or more units without managing the root), `ManagementTarget::DefinitionCreation` (`administration.rs:58`) guards `default_unit IS NOT NULL` and returns `None` (`NotFound`), `creating_department_on` returns `AppError::NotFound("Creating department not found")`, and `DEFINITION_REACH` / `check_definition_reach_on` pass `NULL` to `unit_reaches` (which safely returns `false`). A non-root-manager never falls back to the root.
  - `docs/departments.md` is updated to state this exact behavior (no longer claiming the creating department is "chosen at creation, the root by default").

### D1.4 amendment (resolves `F5`)

1. **Uniform desk `run_as` view check across all non-room desk binding saves:** `bindings.rs::check_run_as` enforces `association::authorize_association(tx, company, run_as, RelatedAssociation::Channel(desk))` (refusing with `AppError::BadRequest("binding.run_as_cannot_see_desk: the binding's run-as person cannot see its desk".into())`) for EVERY non-room desk binding save (`AddressTarget::Desk(desk)` with `command.room_member().is_none()` and `!matches!(change, Change::Deactivate)`), including `BindingService::configure`/`activate`, `provisioning_department.rs`, `blueprint_apply/bindings.rs`, and `provisioning.rs`.
   - `provisioning_department.rs::guard_on` also checks `association::authorize_association` when activating or repointing (not when pausing for a person/none lead), failing early before publishing a draft version, matching its existing comment (`L309`) and 04D's statement (*"The lead desk already refuses a lead who cannot see it"*).
   - Consequence acknowledged and accepted: a parent head or owner sees every direct child's desk and continues to provision/follow lead desks and apply blueprints normally; a root admin (not owner) or grandparent lead without a view grant on a sub-unit's members-only desk is refused `binding.run_as_cannot_see_desk` until granted view or using a `run_as` who can see the desk. Existing pre-04D tests that intentionally configured a desk binding with a `run_as` lacking desk view (`delegated_binding_management_tests.rs:71`, `delegated_administration_runtime_tests.rs:90`, and any blueprint/provisioning tests found during focused runs) will be inspected and updated cleanly with explicit documentation in `TASK.md`.
   - Company-wide bindings (`RelatedAssociation::Company`), agent direct-address bindings (`AddressTarget::Principal(_)`), room member bindings (`command.room_member().is_some()`), and deactivation (`Change::Deactivate`) remain exempt. The actor's own view remains unrequired (`requires_human_view() == false` for `ManageBinding` and `ManageSchedule`).
2. **`schedules.rs::set_enabled_on` (definitive):** When `enabled == true`, `set_enabled_on` calls `check_binding(tx, company, schedule.binding_id, schedule.channel_id)` so re-enabling a schedule whose binding's `run_as` cannot see the desk is refused with `binding.run_as_cannot_see_desk`. Disabling (`enabled == false`) stays unrestricted.
3. **`channel_reply.rs::selected_on` (definitive):** When selecting a responder binding on a desk (`AddressTarget::Desk(desk)`), `selected_on` checks `association::authorize_association(tx, request.company, configuration.run_as(), RelatedAssociation::Channel(RelatedChannelId::new(desk)))` and refuses with `binding.run_as_cannot_see_desk` on `NotFound`. `AddressTarget::Principal(_)` is exempt (not a desk).

### D1.5 amendment (resolves `F8`)

- `PostgresPersistence::binding_options` (`src/adapters/persistence/workflow/authoring_reads.rs:413`) filters channels with `AND desk.kind = 'desk' AND unit_management_role($3, $1, desk.department_id) IS NOT NULL`, aligning with `ui_schedules.rs:263` (rooms are provisioned automatically and never manually bound).

### D1.6 amendments (resolves `F3`, `F4`)

1. **Direct-address agent runtime execution under a non-owner `run_as` (`F3` #1):**
   - Add one shared locked persistence helper `association::authorize_run_association_with_locks(db, company, run, actor, association, locks)` (and `authorize_run_association` wrapper):
     - First calls `association::authorize_association_with_locks(db, company, actor, association, locks)` (which uses `direct_thread_can_view` when `association` is `RelatedAssociation::Thread { target: Principal(_), thread_id }`).
     - If that returns `Err(AppError::NotFound(_))` AND `association` is `RelatedAssociation::Thread { target: AddressTarget::Principal(target_principal), thread_id }`: succeeds iff a `channel_reply_owners` row exists matching `(company, run, actor, target_principal, thread_id)` (with `workflow_runs` matching `binding_id`, `binding_revision`, `actor_id`, `principal_id`, `thread_id`) AND `target_principal` has `kind = 'agent'`. (Callers still enforce `management::authorize_run_with_locks` / `management::authorize_association_on`, proving `actor` manages that agent.)
   - Call this helper from:
     - `workflow/message.rs:49` (`MessageActionAuthority::lock_current`: for `run.association`; for `MessageArguments::Reply { source, .. }`, when `source == run.association` it reuses the same authorization, otherwise `association::authorize_association` applies)
     - `workflow/local_agents/mod.rs:179` (`authorize_run_with_locks_on`)
     - `workflow/jev_authorization.rs:111` (`authorize_on`)
     - `workflow/agent_preparation.rs::owned_agent_desk_on` (extended with the agent-principal branch also verifying `principals.agent_id = agent AND kind = 'agent'`)
   - **`workflow/channel_reply.rs:377` (`validate_reviewers`) disposition:** Keep `association::authorize_association(..., RelatedAssociation::inbox(request.target))`. On an agent's direct address, only the company owner has blanket read access across all direct threads; an admin who cannot read another teammate's private thread with an agent is intentionally refused as a blanket final-reply reviewer on that agent's direct address.
2. **Explicit disposition for every SQL/Rust consumer of `principal_direct_can_view` (`F3` #2):**
   - `public.notification_target_can_view(tenant uuid, desk uuid, target uuid, thread uuid, viewer uuid)` adds `thread uuid` and delegates `target IS NOT NULL` to `public.direct_thread_can_view(tenant, target, thread, viewer)`.
     - `workflow_escalation_person_eligible` (`init_schema.sql:19079`) and `workflow_escalation_agent_eligible` (`init_schema.sql:19269`) pass `COALESCE(run.thread_id, refusal.thread_id)`.
     - Add SQL helper `public.notification_source_thread_id(tenant uuid, source_kind text, source_id uuid) RETURNS uuid` resolving the source's `thread_id` for `notifications` rows (`escalation_notice` → `workflow_escalation_notices` → `case` → `COALESCE(run.thread_id, refusal.thread_id)`, `decision` → `workflow_decisions` → `run.thread_id`, `delivery` → `message_deliveries` → `thread_messages.thread_id`; `NULL` when threadless). `notification_recheck_membership` (`init_schema.sql:1068`), `notification.rs:374`, and `notification/projection.rs:217` pass `notification_source_thread_id(company_id, source_kind, source_id)` into `notification_target_can_view`.
   - `public.workflow_follow_reviewer_eligible` (`init_schema.sql:17841`): replace `principal_direct_can_view(company, run.principal_id, principal.id)` with `public.direct_thread_can_view(company, run.principal_id, run.thread_id, principal.id)`.
   - `src/adapters/persistence/run_counts.rs:18`: use `direct_thread_can_view(run.company_id, run.principal_id, run.thread_id, viewer.id)`.
   - `src/adapters/persistence/delivery/read.rs:62` and `src/adapters/persistence/view_visibility.rs:112`: use `principal_direct_can_view(delivery.company_id, delivery.principal_id, viewer.id) OR EXISTS (SELECT 1 FROM thread_messages AS tm WHERE tm.company_id = delivery.company_id AND tm.message_id = delivery.message_id AND direct_thread_can_view(delivery.company_id, delivery.principal_id, tm.thread_id, viewer.id))`.
   - `src/adapters/persistence/attention.rs`:
     - Run/escalation queries (`L144, L175, L207, L230, L275, L599, L614, L626, L636`): use `direct_thread_can_view(..., COALESCE(run.thread_id, refusal.thread_id), $3)`.
     - `binding_refusal` (`L323, L654`): has no `thread_id` (inbox-level binding configuration error) → intentionally stays `principal_direct_can_view` (owner-only on agent direct inbox).
     - `delivery_failure` (`L351, L659`): uses the same `principal_direct_can_view OR EXISTS (thread_messages ... direct_thread_can_view)` check as `delivery/read.rs`.
3. **Thread-read and inbox-open Rust alignment (`F3` #3):**
   - `src/application/use_cases/thread/inbox.rs:177` (`ThreadUseCases::direct_inboxes`): stop re-filtering agent inboxes with `direct_viewer_access`; verify `inbox.principal.company_id == company_id && context.is_some_and(|access| access.membership.is_team() && (inbox.principal.direct_viewer_access(access) || inbox.principal.kind == PrincipalKind::Agent))` (SQL `participant.rs::direct_inboxes` already enforces `direct_inbox_can_open`).
   - `src/application/use_cases/thread/reads.rs`: add `require_readable_thread(viewer, scope)` (loads `principal` + `context` + fresh `thread` via `get_thread_by_id` and enforces `thread.belongs_to(company_id, target) && principal.direct_thread_viewer_access(context, &thread.participant_principal_ids)` for `Principal` targets, and `readable_channel` for `Desk` targets). Use it BEFORE and AFTER payload reads in `readable_thread`, `get_thread_history`, `get_thread_messages_after`, `get_thread_message_view`, `get_message_audit`, and `viewer_email_reply_context` (replacing `require_readable_inbox` in `project_messages` and `get_message_audit` for `Principal` targets). `list_inbox_threads` and `inbox_threads_after` filter at SQL level by `participant_filter: Option<PrincipalId>` when `!principal.direct_viewer_access(context)` AND re-check `direct_thread_viewer_access` on every returned thread in `project_thread_titles`.
4. **Person-to-agent writes, owner standing, `writable_address_directory`, and `Principal::direct_access` (`F4`):**
   - **Owner standing (settled):** Per Plan 11 README L81/L104, `principal_direct_can_participate` grants NO owner exemption on private agent addresses: the owner writes iff `request_allowance` admits them from an active unit they belong to (root-homed agents are automatically reachable via root membership; sub-unit agents require placement, one-step head role, or a request rule). Any existing test assuming owner bypass on a sub-unit private agent will be updated and documented explicitly in `TASK.md`.
   - **`writable_address_directory` (`routing.rs:964-971`):** For `inbox.principal.kind == PrincipalKind::Agent && !inbox.principal.open_to_public`, filter with `self.committer.relay_target_admits(company.id, sender, None, AddressTarget::Principal(inbox.principal.id)).await?` (backed by SQL `principal_direct_can_participate`) instead of `inbox.principal.direct_access(context).authorized`. Keep `direct_access` for `Person` and public `Agent` targets.
   - **`Principal::direct_access` & `Inbox::participant_access` disposition:** `Principal::direct_access` (`participant.rs:67-83`) retains `trusted = context.membership.is_team()` (required for spam scoring at `routing.rs:456`); for private `PrincipalKind::Agent` targets (`!open_to_public`) with a team sender, `access.authorized` is authoritatively supplied by SQL `principal_direct_can_participate` via `committer.relay_target_admits` in `routing.rs::addressed_inbox`, `routing.rs::authorize_channel`, and `routing.rs::writable_address_directory`, matching `inbound_target.rs:142` and `admission_source.rs:102`. `address_tests/direct.rs:116-128` keeps SQL-vs-domain parity for `Person`, retired `External`, public `Agent`, and outsiders, and verifies `principal_direct_can_participate` against `request_allowance` for private `Agent` targets.

---

## Architecture gate `11A-P04-D1` (revision 1 — historical, superseded where amended by revision 2)

### D1.1 — Batch 04A: Run control and `authorize_company` caller classification (Proposal 3)

**Invariants:**
1. A person may control (cancel/retry) a run when they manage the run's unit and can see its desk (or direct thread). A run with no desk (`RelatedAssociation::Company`) belongs to the root (`ManagementTarget::Root`); a run on an agent's direct address (`AddressTarget::Principal(agent)`) belongs to the agent's home unit (`ManagementTarget::Agent(agent_id)`), matching `LifecycleAuthorizer` and `management::target_on`.
2. Application preflight (`WorkflowService::cancel`/`retry` -> `LifecycleAuthorizer::authorize`) and locked persistence (`controls.rs::control`, `escalation_commands.rs::cancel_on`) ask the same management predicate (`unit_management_role` / `agent_management_role`) and the same view predicate (channel `viewer_access` / `authorize_channel`, or direct thread view).
3. Lock order in `controls.rs::control` is preserved: `users FOR SHARE` → `authority::authorize_person_with_locks` (`companies FOR NO KEY UPDATE`, `department_members`/`principals FOR SHARE`) → `management_role_on(..., ManagementTarget::AnyUnit)` (non-managers fail closed with `NotFound` before touching `workflow_runs`) → `workflow_runs FOR UPDATE OF run` → `management::authorize_locked_association_with_locks` + `association::authorize_association`. No deadlock against admission/completion.
4. `WorkflowService::cancel` and `WorkflowService::retry` replace their initial `RelatedAssociation::Company` + `Cancel`/`Retry` preflight (which demanded `ManagementTarget::Root` before reading `head`) with `RelatedAssociation::Company` + `WorkflowOperation::ListManaged` (`ManagementTarget::AnyUnit`), then authorize `head.association` with `WorkflowOperation::Cancel`/`Retry`.
5. Company-wide run listing views (`inspectable_runs` in `src/adapters/persistence/thread_activity.rs:36`, attention team work views in `src/application/attention.rs`) remain with company administration (`administers_company()`).

**`authorize_company` caller audit (all 17 production caller groups, exhaustive via `trail grep authorize_company`):**

Introduce `authority::authorize_company_admin` / `authorize_company_admin_with_locks` (same company/member/principal row locks as `authorize_person_with_locks`, plus `level.membership.administers_company()` — owner or root admin only, excluding a root lead who is not an admin). Retain `authority::authorize_company` (root management: `unit_management_role(..., NULL)`) ONLY for callers sorted into **root's manager**.

| # | Call site | Gate above it | Classification | Decision & doc alignment |
|---|---|---|---|---|
| 1 | `workflow/controls.rs:85` (`control`: cancel/retry) | `WorkflowService::cancel`/`retry` (`LifecycleAuthorizer`) | **Scoped to a unit** | Manage run's unit (root if no desk) + view its desk/thread. Update `docs/departments.md` & `docs/workflow-operations.md`. |
| 2 | `workflow/escalation_commands.rs:138` (`cancel_on`) | `EscalationService` (escalation reviewer) | **Scoped to a unit** | Same run-control rule as #1 (`docs/departments.md:269`: "cancelling also needs permission to control that run"). |
| 3 | `workflow/action_reconciliation/mod.rs:58,84` (`association`, `snapshot`), `settlement.rs:20` (`settle`), `workflow/message.rs:103` (`MessageActionAuthority::lock_resource`) | `ReconciliationService` -> `LifecycleAuthorizer(..., head.association, WorkflowOperation::Reconcile)` (already unit-scoped!) | **Scoped to a unit** | Match `LifecycleAuthorizer::Reconcile`: `authorize_person_with_locks` + lock run head + `management::authorize_locked_association_with_locks` + `association::authorize_association`; `message.rs:103` uses `management::authorize_run_with_locks` (matching `message.rs:78` `current_message_on`). |
| 4 | `workflow/agent_history_views/mod.rs:27` (`anchor_on` -> `page_inner`, `detail_inner`) | `routes/workflows/history.rs` & `ui/runs/history.rs` -> `LifecycleAuthorizer(..., head.association, WorkflowOperation::Inspect)` (already unit-scoped!) | **Scoped to a unit** | Match `LifecycleAuthorizer::Inspect`: `authorize_person_with_locks` + read anchor + `management::authorize_locked_association_with_locks` + `association::authorize_association`. |
| 5 | `workflow/message_receipts.rs:632` (`run_admission_on`) | Outbox delivery worker for explicit `message.send`/`reply`/`ask` (where `message.rs:78` `current_message_on` is already unit-scoped!) | **Scoped to a unit** | `management::authorize_run_with_locks` so explicit messages from unit-lead runs are not spuriously revoked at delivery. |
| 6 | `workflow/escalation_assignment.rs:51` (`reassign_on`) & `notification/agent_notice_route.rs:104` (`eligible_on`) | Escalation manual reassignment to an agent / notification worker checking an agent direct binding's `run_as` | **Scoped to a unit** | `management::authorize_association_on(db, company, actor, RelatedAssociation::Principal(agent_principal))` — the `run_as` must manage that agent's home unit (and still pass source-case scope check `authorize_on` / `source_association`). Note: do NOT require `principal_direct_can_view` on the agent's direct inbox for its own binding's `run_as`, because under 04F a unit manager/admin who isn't owner has no blanket read of all threads on that agent's direct inbox (while `source_association` still enforces view of the escalated case!). |
| 7 | `workflow/escalation_tools.rs:28` (`lock_current`) | Workflow worker running `escalation.read`/`respond` tool for a run | **Scoped to a unit** | `management::authorize_run_with_locks` (consistent with the run's own unit authority; per-case visibility is still enforced by `escalations::read_prelocked_on` and case assignment). |
| 8 | `memory/tenants.rs:36` (`lock_authority` -> enable, disable, retry, read tenant, capture, privacy) | `routes/workflows/ui/memory.rs` (relies on persistence returning `NotFound` -> `"require company owner or admin"`) | **Company administration** | Switch to `authorize_company_admin`. Matches `docs/departments.md:468` ("memory ... Company administration: the owner and root admins"), UI denial text (`pages/company_memory::denied`), and Plan 11 README L113 ("Owners and admins can set an agent's memory outside a desk..."). Supersedes Plan 06's accidental root-lead admission. |
| 9 | `local_agents/mod.rs:39` (`authorize`), `workflow/local_agents/delivery.rs:23` (`OperationOrigin::Direct`) | `routes/local_machines.rs`, `routes/local_agents.rs`, `routes/ui_local_agents.rs` (rely on persistence) | **Company administration** | Switch to `authorize_company_admin` / `authorize_company_admin_with_locks`. Matches `docs/departments.md:468` ("local agents ... Company administration: the owner and root admins"). |
| 10 | `workflow/local_agents/mod.rs:202` (`lock_current_with_locks`) | Workflow worker executing a `local_agent` step in a workflow run | **Company administration** | Switch to `authorize_company_admin_with_locks` (local machines are company-admin owned, matching #9 and `docs/departments.md:468`). |
| 11 | `model_usage/report.rs:86` (`authorize` -> `save_model_price`) | `routes/model_usage.rs:120` (relies on persistence; `report_scope` already uses `unit_management_role(..., NULL)` for root-level read) | **The root's manager** | Keep `authorize_company` (root management). Matches `report_scope` and `docs/departments.md:543` ("root managers all of them, and only root managers change prices"). |
| 12 | `workflow/workflow_tools.rs:231,291,319` (`register`, `revoke`, `workflow_tools`) | `routes/workflows/tools.rs`, `ui/authoring/tools.rs` (rely on persistence) | **Company administration** | Switch to `authorize_company_admin`: registered workflow tools are a single company-wide namespace callable across units. Document explicitly in `docs/departments.md` and `docs/custom_tools.md`. |
| 13 | `workflow/jev.rs:80,100,120,136` (`edit_on`, `list`, `read`, `create`) & `workflow/jev_authorization.rs:110` (`authorize_on`) | `routes/workflows/jev.rs`, `ui/typesafe.rs`, and JEV runtime worker | **Company administration** | Switch to `authorize_company_admin`: TypeSafe (JEV) connections are company-wide credentials/connections with no unit column (`docs/departments.md:468`: company connections are company administration). |
| 14 | `workflow/provisioning.rs:877` (`create_assistant_channel`) | Assistant provisioning endpoint (note sibling `assistant_channel_result` at L898 ALREADY checks `owner OR admin`!) | **Company administration** | Switch to `authorize_company_admin`, aligning `create_assistant_channel` with `assistant_channel_result` at L898 and `docs/custom_tools.md:48` ("company owners/admins"). |
| 15 | `workflow/resources.rs:83` (`authorize_use_on`, non-HTTP/MCP fallback for messaging & JEV inspection) | `ResourceDirectory::inspect`, `action_reconciliation/resources.rs` | **Company administration** | HTTP/MCP connections already use `authorize_person_with_locks` (any company member, reach checked per unit). Non-HTTP/MCP fallback (JEV / company-level messaging inspection) switches to `authorize_company_admin` (matching #13; explicit unit-scoped messaging runs use `message.rs:78` `authorize_run_with_locks`, not `authorize_use_on`). |

*(Note: `agent_authoring/reads.rs:106` `authorize_company_authoring` is a distinct method name on `AgentAuthoringReads` and does not call `workflow::authority::authorize_company`.)*

**Failure modes:**
- A unit head without view on their unit's desk (e.g., grandparent lead of a grandchild unit's members-only desk) is refused run control (`NotFound`) by both `LifecycleAuthorizer` and `controls.rs`.
- A sibling unit's head is refused (`NotFound`) by both `LifecycleAuthorizer` and `controls.rs`.
- A root lead (not admin/owner) CAN control runs on any desk they can see and company-scoped runs (manages root), CAN change model prices (root manager), CANNOT change memory settings, local machines, workflow tools, or TypeSafe connections (company administration).

---

### D1.2 — Batch 04B: Spend caps written by parent's manager (Proposal 4)

**Invariants:**
1. Writing (`set_on`, `clear_on`, `replace_unit_budgets`) a non-root unit's spend cap requires managing the unit's **parent** (`unit_management_role(actor, company, unit.parent_id) IS NOT NULL`), matching role/archive/rename writes.
2. Writing the **root** unit's spend cap requires **owner or root admin** (`level.membership.administers_company()`), NOT a root lead.
3. Reading a unit's spend caps and counted spend (`states_on`, `unit_budgets_on` in usage report, department workspace overview) remains available to the **unit's own manager** (`ManagementTarget::Unit(unit)`).
4. Lock order in `unit_budgets.rs::authorize_on`: `authorize_person_with_locks` (company `FOR NO KEY UPDATE`, member/principal `FOR SHARE`) → lock `departments` row (`SELECT parent_id, is_root, archived_at IS NOT NULL FROM departments WHERE company_id = $1 AND id = $2 FOR SHARE`) → if `is_root`, require `level.membership.administers_company()`, else require `management_role_on(db, actor.user_id(), company, ManagementTarget::Unit(parent_id))` → refuse if archived (`AppError::UnitArchived`).
5. UI (`DepartmentCapabilities::manages_budgets`, `company_departments.rs::budgets_card`): renders the read-only spend/caps table for any manager of the unit, and renders the edit `<form>` ONLY when `manages_budgets(department)` is true (parent manager for non-root, owner/root admin for root, and not archived).
6. Blueprint apply (`blueprint_apply/units.rs::set_budget`) already delegates to `unit_budgets::set_on`/`clear_on` and automatically inherits the rule; blueprint tests/docs stay consistent.

---

### D1.3 — Batch 04C: One default unit (Proposal 5)

**Invariants:**
1. One SQL function `public.default_unit(checked_user uuid, checked_company uuid) RETURNS uuid` in `migrations/20260817000000_init_schema.sql`:
   - If the person manages the root (`public.unit_management_role(checked_user, checked_company, NULL) IS NOT NULL`): return the **root** unit ID.
   - Else let `headed` = distinct active (non-archived) units where the person holds a heading role (`public.heads_unit(holder)`):
     - If `count(headed) = 1`: return that single headed unit ID.
     - If `count(headed) > 1`: return `NULL` (creator heads multiple units and must choose; never falls back to a member-only unit or root).
   - Else (`count(headed) = 0`): let `memberships` = distinct active (non-archived) non-root units (`NOT unit.is_root`) where the person is placed (`department_members` with `root_user_id IS NULL` UNION `department_roles`):
     - If `count(memberships) = 1`: return that single unit ID.
     - Else: return `NULL` (none, and the form asks).
2. Remove the diverging copies `resource_default_unit` and `workflow_creating_department` (No Backward Compatibility) and point all three consumers at `public.default_unit(checked_user, checked_company)`:
   - **Knowledge** (`src/adapters/persistence/knowledge/permissions.rs::load`): replace inline `placements` match with `SELECT public.default_unit($1, $2)` (using the same transaction). Note: for an owner/admin who also belongs to a sub-unit, the unified rule now returns **root** (matching the spec: "the root for a person who manages it; else ...").
   - **Resources** (`src/adapters/persistence/administration.rs::default_resource_unit`, `src/adapters/persistence/workflow/http.rs:279`): call `SELECT public.default_unit($1, $2)`. Note: when creating a skill/connection without an explicit `unit_id`, management of the returned unit is still enforced, so a non-manager member whose `default_unit` returns their single membership is still refused resource creation by the management check.
   - **Workflow definitions** (`src/adapters/persistence/administration.rs::creating_department_on`, `management_role_on` `DefinitionCreation` arm, `unit_resources.rs:456`, `authoring_reads.rs:49`): call `public.default_unit($1, $2)`. In `DefinitionCreation`, explicitly guard `default_unit IS NOT NULL` before calling `unit_management_role($1, $2, default_unit)` so `NULL` is NEVER misinterpreted as `checked_unit IS NULL` (= Root)! A definition no longer falls back to the root for a person who does not manage the root; a lead of one unit who is also a member of a second unit now gets their headed unit instead of falling back to root and being refused.
3. Update `docs/departments.md` to state the actual rule for workflow definitions, resources, and knowledge (no longer claiming the workflow definition's creating department is "chosen at creation, the root by default").

---

### D1.4 — Batch 04D: Run-as must see the desk at save (Proposal 6)

**Invariants:**
1. `WorkflowOperation::ManageBinding` and `WorkflowOperation::ManageSchedule` keep `requires_human_view() == false` so the **actor** (the manager configuring the binding or schedule) still does not need conversation view on the desk.
2. Saving (configuring or activating, i.e., `!matches!(change, Change::Deactivate)`) a **desk** binding (`AddressTarget::Desk(desk)` when `command.room_member().is_none()`) in `src/adapters/persistence/workflow/bindings.rs::check_run_as` checks `association::authorize_association(tx, company, run_as, RelatedAssociation::Channel(RelatedChannelId::new(desk)))`.
   - If `Err(AppError::NotFound(_))`: refuse with `AppError::BadRequest("binding.run_as_cannot_see_desk: the binding's run-as person cannot see its desk".into())`.
   - **Company-wide bindings** (`RelatedAssociation::Company`): exempt.
   - **Agent direct-address bindings** (`AddressTarget::Principal(_)`): not a desk; exempt (needed because under 04F non-owner unit managers do not have blanket view of an agent's direct inbox).
   - **Room member bindings** (`command.room_member().is_some()`): rooms have their own roster/automation-actor rule (`check_room_run_as`); exempt.
   - **Deactivating** a binding (`Change::Deactivate`): exempt, so a manager can always stop a binding even if `run_as` lost desk view.
3. Saving a schedule (`schedules.rs::create_on`, `update_on`, and `revalidate_schedules` when reconfiguring a binding used by schedules) already calls `incompatibility`, which checks `association::authorize_association(tx, company, configuration.run_as(), channel_association(channel))`; include the named reason `binding.run_as_cannot_see_desk` in its refusal message so bindings and schedules report the same named code. Also check `check_binding` in `set_enabled_on` when enabling (`enabled == true`) a previously paused schedule whose binding's `run_as` cannot see the desk? Keep `create_on`/`update_on`/`revalidate_schedules` refusing save, and if `set_enabled_on(true)` enables a schedule, checking `check_binding` prevents re-enabling a broken schedule too (without breaking disable).
4. Runtime occurrence admission (`admission.rs`) continues to check `association::authorize_association` as today, so if `run_as` loses desk view *after* save, the occurrence is still refused.

---

### D1.5 — Batch 04E: Desk pickers (Proposal 7, desks only)

**Invariants:**
1. Per the 2026-12-02 ruling, proposal 7 applies to **desks only**; people pickers remain company-wide (04E item 2 is unchanged).
2. `PostgresPersistence::binding_options` (`src/adapters/persistence/workflow/authoring_reads.rs:413`): restrict `channels` query to desks of units the `author` manages:
   ```sql
   SELECT desk.id, desk.name, true, ''
     FROM channels AS desk
    WHERE desk.company_id = $1
      AND unit_management_role($3, $1, desk.department_id) IS NOT NULL
    ORDER BY desk.name, desk.id LIMIT $2
   ```
   (Wait: check whether rooms should also be filtered or kept consistent with existing `binding_options`: currently `binding_options` selected from `channels WHERE company_id = $1`; adding `unit_management_role($3, $1, desk.department_id) IS NOT NULL` scopes it strictly to managed units — a unit's head sees its own subtree's desks and no sibling's!)
3. Check other desk pickers (schedule creation desk list in `src/application/use_cases/schedule.rs` / `ui_schedules.rs`, etc.) during implementation to ensure no other desk picker leaks unmanaged sibling desks.

---

### D1.6 — Batch 04F: Agent direct threads and person senders (Proposal 8)

**Invariants — Part 1 (Reading an agent's direct thread):**
1. **Inbox-wide view (`Principal::direct_viewer_access` in `src/domain/entities/participant.rs:86` and SQL `principal_direct_can_view(tenant, target, viewer)` in `migrations/20260817000000_init_schema.sql:17483`):**
   - For `PrincipalKind::Agent`: return `true` ONLY for the company **owner** or the agent principal itself (`actor.id = recipient.id OR actor.user_id = company.user_id`), matching `PrincipalKind::Person`. Team members no longer get blanket read access to an agent's direct threads.
2. **Thread-level view (`Principal::direct_thread_viewer_access(&self, context, participants: &[PrincipalId]) -> bool` and SQL `public.direct_thread_can_view(tenant, target, thread, viewer) RETURNS boolean`):**
   - Returns `true` iff `direct_viewer_access` / `principal_direct_can_view` is `true`, OR (`target.kind = 'agent'` AND `viewer` is a live team member/agent AND `(tenant, target, thread, viewer)` is in `thread_principals`).
   - Used by:
     - `ThreadUseCases::readable_thread` (and therefore `get_thread_history`, `get_thread_messages_after`, `get_thread_message_view`, `get_message_audit`, `viewer_email_reply_context`, and SSE thread streams)
     - `ThreadUseCases::require_note_target` and `internal_note.rs` (`hold_direct_authority`, `note_actor_role`, `tombstone_internal_note`)
     - `workflow/association.rs::authorize_association_with_locks` and `workflow/authorization.rs::LifecycleAuthorizer` when `association` is `RelatedAssociation::Thread { target: AddressTarget::Principal(_), thread_id }`
     - `workflow/attention.rs` (for runs/escalations carrying a `thread_id`)
3. **Direct inbox listing and opening (`direct_inboxes`, `readable_inbox`, `list_inbox_threads`, `inbox_threads_after`):**
   - SQL `public.direct_inbox_can_open(tenant, target, viewer) RETURNS boolean`: `principal_direct_can_view(tenant, target, viewer)` OR (`recipient.kind = 'agent'` AND viewer is a live team member AND (`principal_direct_can_participate(tenant, target, viewer, NULL)` OR `EXISTS (SELECT 1 FROM thread_principals WHERE company_id = tenant AND target_principal_id = target AND principal_id = viewer)`)).
   - `participant.rs::direct_inboxes` and `ThreadUseCases::require_readable_inbox` / `direct_inboxes` use `direct_inbox_can_open` for `PrincipalKind::Agent` so a person who may write to the agent (or already participates in a thread with it) can open the agent's direct inbox in the UI to compose or view their own threads, while a non-participant who cannot write gets 404 and does not see the agent in their sidebar.
   - `list_inbox_threads` and `inbox_threads_after` on `AddressTarget::Principal(agent)`: if `!principal.direct_viewer_access(context)` (i.e., not the owner), filter at the SQL query level to threads where `viewer`'s principal is in `thread_principals` (`participant_filter: Option<PrincipalId>`), preserving cursor pagination without leaking or starving pages on other people's threads!
4. **Agent runtime execution on its own direct address (`agent_preparation.rs::owned_agent_desk_on`):**
   - When an agent runs on its own direct address under a non-owner `run_as` (e.g., an admin or unit manager who is not a participant on that customer/teammate thread), `authorize_model_source_on` falls back to checking that `channel_reply_owners` owns the run for `target_principal` AND `target_principal` is the acting `agent`'s own principal (`principals.agent_id = agent AND kind = 'agent'`). This ensures direct-address agent replies keep working when the agent is owned by a delegated manager or admin.

**Invariants — Part 2 (Person writing to an agent's direct address):**
1. **SQL `public.principal_direct_can_participate(tenant, target, writer, asking)`:**
   - When `recipient.kind = 'agent'`:
     - `recipient.open_to_public` → `true` (public agent address remains open to anyone).
     - `actor.id = recipient.id` → `true` (self).
     - `actor.kind = 'agent'` → `request_allowance(tenant, actor.id, asking, agent_home) IS NOT NULL` (unchanged from p03).
     - `actor.kind = 'person'` AND `team.allowed` → `EXISTS` an active (non-archived) unit `u` the person belongs to (`department_members` where `principal_id = actor.id` — including root membership — UNION `department_roles` where `principal_id = actor.id`) such that `public.request_allowance(tenant, actor.id, u.department_id, agent_home) IS NOT NULL`!
       - Same unit / member or role holder of agent's home / head one step up or down → admitted by `request_allowance`'s default arms.
       - Unrelated unit with no rule → `NULL` for every unit the person belongs to → refused.
       - Unrelated unit with a request rule naming that unit (or an ancestor) → non-NULL → admitted.
       - Agent with no home or archived home → `NULL` → refused (unless `open_to_public`).
       - No owner exemption on a private agent address if the owner is not admitted by `request_allowance` (consistent with Proposal 1 & Proposal 8: "a person writes to an agent's address under the same request rule as an agent"; note that if the agent is root-homed, every team member including the owner belongs to root so `asking = asked` admits them; if the agent is in a child unit under root, an owner who is not a member/role-holder/head of root or the child needs a rule or placement — wait: check if existing owner tests write to a sub-unit agent's direct address!).
2. **Routing & bounce directory (`routing.rs::addressed_inbox`, `authorize_channel`, `writable_address_directory`):**
   - For any `AddressTarget::Principal(id)` where `principal.kind == PrincipalKind::Agent` and `!principal.open_to_public`, when `origin` is NOT an agent relay and `context.membership.is_team()` with `Some(sender_principal)`: query the database (`committer.relay_target_admits(company_id, sender_principal, None, AddressTarget::Principal(id))`, which calls `principal_direct_can_participate(company, id, sender_principal, NULL)`!).
   - Thus routing (`addressed_inbox`, `authorize_channel`), bounce directory (`writable_address_directory`), commit guard (`inbound_target.rs:142`), and workflow admission (`admission_source.rs:102`) ALL enforce the exact same single SQL function `principal_direct_can_participate`.

---

## Contract impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
|---|---|---|---|
| Run control authority (`WorkflowService::cancel/retry`, `controls.rs::control`, `escalation_commands.rs::cancel_on`) | `WorkflowService`, `LifecycleAuthorizer`, `controls.rs`, `escalation_commands.rs`, `routes/workflows/bindings.rs::controllable_run`, `ui/runs/{controls,history}.rs`, `reconciliation/service.rs`, `action_reconciliation`, `agent_history_views`, `message_receipts.rs`, `resources.rs::authorize_use_on` | Application preflight, HTTP/UI gates, and locked DB check agree on unit management + desk/direct-thread view; built-in messaging inspection allows `AnyUnit`; `inspectable_runs` and team work views stay `administers_company` | `run_control_` matrix + existing `workflow_control_*`, `escalation_command*`, `action_reconciliation*`, `agent_history*` |
| `authorize_company` split (`authorize_company_admin` vs `authorize_company` vs unit-scoped) | All 15 caller groups (25 call sites) in D1.1 table + SQL twin `workflow_escalation_agent_eligible`; `memory/tenants.rs`, `local_agents/mod.rs`, `workflow/local_agents/*`, `workflow/workflow_tools.rs`, `workflow/jev*.rs`, `workflow/provisioning.rs`, `workflow/resources.rs`, `model_usage/report.rs` | Lock order (`users` → `companies FOR NO KEY UPDATE` → `department_members`/`principals FOR SHARE`) preserved; `workflow_escalation_agent_eligible` matches `reassign_on`/`eligible_on`; docs match code | `run_control_` + Rust/SQL escalation-agent equivalence test + `delegated_admin_memory_settings_` + `local_machine` + `workflow_tools` + `jev` + `model_usage` focused tests |
| Spend cap write authority (`unit_budgets.rs::authorize_on`, `DepartmentCapabilities::manages_budgets`, `budgets_card`, `department_workspace/mod.rs`) | `set_on`, `clear_on`, `replace_unit_budgets`, `states_on`, `ui_departments.rs`, `company_departments.rs`, `department_workspace/mod.rs:255`, `blueprint_apply/units.rs` | Parent manager writes child cap; owner/root admin writes root cap; unit manager still reads cap/spend; settings menu and card hide edit affordance when `!manages_budgets`; archived unit refuses write | `unit_budget_authority_` + `ui_departments` budget tests + `blueprint` budget tests |
| Default unit (`public.default_unit`) | `knowledge/permissions.rs`, `administration.rs::default_resource_unit`, `administration.rs::creating_department_on`, `administration.rs::management_role_on` (`DefinitionCreation`), `workflow/http.rs`, `unit_resources.rs`, `workflow/authoring_reads.rs` | Replaces `resource_default_unit` and `workflow_creating_department`; `NULL` never passed as Root to `unit_management_role`; workflow definition creation refuses `NULL` (`NotFound`), documented in `docs/departments.md` | `default_unit_` matrix across knowledge, resources, and workflow definitions + `unit_resource_` + `knowledge_scope_` + `delegated_definition_` |
| Run-as desk view at save (`bindings.rs::check_run_as`, `provisioning_department.rs::guard_on`, `channel_reply.rs::selected_on`, `schedules.rs::{incompatibility, set_enabled_on}`) | `BindingService::configure`/`activate`, `save_binding_on` (including `provisioning_department.rs`, `blueprint_apply/bindings.rs`, `provisioning.rs`), `channel_reply.rs::selected_on`, `schedules.rs::{create_on, update_on, revalidate_schedules, set_enabled_on}` | Refuses `binding.run_as_cannot_see_desk` on all non-room desk binding/responder/schedule saves and schedule re-enables when `run_as` lacks desk view; company-wide, agent direct, room member bindings, and deactivation/disable exempt; actor's own view stays unrequired | `binding_run_as_view_` + `delegated_schedule_admission_` + `delegated_binding_management_` |
| Desk picker scope (`authoring_reads.rs::binding_options`) | `ui/authoring/bindings.rs`, `ui/authoring/reviewer_picker.rs`, `ui/runs/mod.rs`, `ui_schedules.rs` | Filters `channels` by `desk.kind = 'desk' AND unit_management_role($3, $1, desk.department_id) IS NOT NULL`; people picker stays company-wide | `picker_scope_` + `unit_resource_selection_offers_` |
| Agent direct thread view & person write (`Principal::{direct_viewer_access, direct_thread_viewer_access}`, `principal_direct_can_view`, `direct_thread_can_view`, `direct_inbox_can_open`, `notification_target_can_view`, `notification_source_thread_id`, `workflow_follow_reviewer_eligible`, `workflow_escalation_agent_eligible`, `principal_direct_can_participate`) | `participant.rs` (domain & persistence), `thread/{reads,inbox,mod}.rs`, `thread/ingest/routing.rs`, `thread/{inbound_target,internal_note}.rs`, `workflow/{association,authorization,agent_preparation,message,local_agents/mod,jev_authorization,channel_reply,admission_source}.rs`, `notification/{mod,projection,agent_notice_route}.rs`, `attention.rs`, `delivery/read.rs`, `view_visibility.rs`, `run_counts.rs` | Non-participant team members cannot read agent direct threads; participants read only their own threads (with pre- and post-payload thread-level checks); owner reads all; persons write only via `request_allowance` (no owner bypass on private sub-unit agents) including `writable_address_directory`; non-owner `run_as` direct-address agent runtime works via `authorize_run_association_with_locks` | `agent_thread_view_` + `request_person_` + `direct_thread_` + `request_relay_` |

---

## Acceptance mapping (`11A-P04-B1-R1`)

| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
|---|---|---|---|---|
| 04A.1 Run control (unit manager + desk view; no-desk = root; app = locked DB) | `WorkflowService::cancel`/`retry`, `LifecycleAuthorizer::authorize`, `controls.rs::control`, `escalation_commands.rs::cancel_on`, `routes/workflows/bindings.rs::controllable_run`, `ui/runs/{controls,history}.rs`, `reconciliation/service.rs` over owner, root admin (with/without view), root lead, grandparent head (no view), parent head, unit head, sibling head, member with view; desk run and company-scoped run | App preflight and locked DB check return identical allow/deny verdicts for every matrix cell; unit head and parent head cancel desk runs; grandparent head without view, root admin without view, sibling head, and member get `NotFound` | `run_control_matrix_matches_application_preflight_and_locked_persistence` (`logs/11A-P04-B1-R1-tests.txt`, `logs/11A-P04-B1-R1-list.txt`) | Implemented / in review |
| 04A.2 `authorize_company` caller sorting + SQL twin + code/docs agreement | Root lead (not admin) vs owner/admin vs unit lead against memory settings, local agents, workflow tools, TypeSafe connections, assistant provisioning, model pricing, built-in messaging inspection, and SQL `workflow_escalation_agent_eligible` vs Rust `agent_notice_route`/`management` | Root lead refused on company-admin callers (memory, local agents, workflow tools, JEV, JEV resource inspect), admitted on root-manager caller (model pricing) and built-in messaging inspection; SQL `workflow_escalation_agent_eligible` equals Rust and delivers end-to-end under unit-manager `run_as`; `docs/departments.md` and `docs/custom_tools.md` updated | `run_control_company_admin_callers_exclude_root_lead_while_model_prices_admit_root_manager`, `run_control_escalation_agent_eligible_sql_matches_rust_for_unit_manager_run_as` (`logs/11A-P04-B1-R1-tests.txt`) | Implemented / in review |
| 04A.3 Company-wide run views stay company administration | `inspectable_runs` (`thread_activity.rs`) and attention team work views | Root lead gets empty set from `inspectable_runs`; owner and root admin keep it | `run_control_matrix_matches_application_preflight_and_locked_persistence` (`logs/11A-P04-B1-R1-tests.txt`) | Implemented / in review |
| 04B Spend caps written by parent's manager; root by owner/admin; unit manager still reads; blueprint planner aligned | `unit_budgets::{set_on, clear_on, states_on}`, `replace_unit_budgets`, `DepartmentCapabilities::manages_budgets`, `company_departments.rs::budgets_card`, `department_workspace/{mod,detail}.rs`, `blueprint/{operation,plan/mod,plan/units,preview,mod}.rs`, `provisioning_blueprint_tools.rs` | Unit's own head refused write (`NotFound`), sees read-only card with no `<form`, has no `"Spend caps"` menu/detail link, still reads `states_on`; parent's head writes child cap; root head refused root cap (and blueprint preview marks `permitted: false`); owner and root admin write root cap | `unit_budget_authority_follows_the_parents_manager_and_company_admin_for_root`, `unit_budget_authority_ui_hides_edit_form_and_menu_link_for_own_head_and_root_lead`, `blueprint_apply_authorization_permitted_matches_apply`, `department_workspace_captions_and_menus_follow_each_reader` (`logs/11A-P04-B1-R1-tests.txt`) | Implemented / in review |
| 04C One default unit shared by knowledge, resources, workflow definitions | `public.default_unit`, `knowledge/permissions.rs`, `administration::{default_resource_unit, creating_department_on, management_role_on}`, `workflow/http.rs`, `unit_resources.rs`, `workflow/authoring_reads.rs` | All three callers return the exact same unit (or `None`) across the 8-actor matrix; two-unit head gets `None` and `DefinitionCreation` never falls back to root; single-unit head who is also member elsewhere gets their headed unit; `docs/departments.md` updated | `default_unit_shared_matrix_across_knowledge_resources_and_workflows`, `unit_head_matrix_over_holders_and_archived_units`, `knowledge_scope_upload_requires_current_placement_and_parent_lead_without_sideways_grants` (`logs/11A-P04-B1-R1-tests.txt`) | Implemented / in review |
| 04D Run-as must see desk at save (company-wide/agent-direct/room/deactivate exempt; actor's view not required) | `bindings.rs::check_run_as`, `provisioning_department.rs::guard_on`, `channel_reply.rs::selected_on`, `schedules.rs::{incompatibility, set_enabled_on}` | Save refused with `binding.run_as_cannot_see_desk` when `run_as` lacks desk view (bindings, schedules create/update/re-enable, responders, department lead desk provisioning, blueprint apply); accepted after view grant; company-wide/agent-direct/deactivate/disable exempt; revoking view later refuses occurrence admission | `binding_run_as_view_refuses_blind_run_as_at_save_allows_after_grant_and_refuses_occurrence_if_lost`, `channel_reply_binding_separates_management_from_current_run_as_visibility`, `delegated_admin_binding_service_configures_activates_and_pauses_captured_messaging`, `blueprint_binding_authorization_permitted_matches_apply` (`logs/11A-P04-B1-R1-tests.txt`) | Implemented / in review |
| 04E Desk pickers scoped to managed units (people pickers unchanged per 2026-12-02 ruling) | `PostgresPersistence::binding_options` (`authoring_reads.rs:413`) and `ui_schedules.rs` | Unit head sees own unit and descendant desks, zero sibling desks, zero root desk, zero rooms; people list stays company-wide | `picker_scope_desks_limited_to_managed_subtree_while_people_stay_company_wide` (`logs/11A-P04-B1-R1-tests.txt`) | Implemented / in review |
| 04F.1 Agent direct threads read by participants and owner only | `direct_viewer_access`, `direct_thread_viewer_access`, `principal_direct_can_view`, `direct_thread_can_view`, `direct_inbox_can_open`, `notification_target_can_view`, `notification_source_thread_id`, `workflow_follow_reviewer_eligible`, `ThreadUseCases::{readable_thread, list_inbox_threads, inbox_threads_after, get_thread_history, get_message_audit, add_internal_note, direct_inboxes}`, `workflow/{association,authorization,agent_preparation,message,local_agents/mod,jev_authorization}.rs`, `attention.rs`, `delivery/read.rs`, `view_visibility.rs`, `run_counts.rs` | Non-participant team member (even root admin) refused on agent's direct thread (`NotFound` / `false`); participant reads own thread only; owner reads all; non-owner `run_as` direct-address agent runtime works via `authorize_run_association_with_locks` | `agent_thread_view_restricts_direct_threads_to_participants_and_owner`, `direct_thread_public_agent_admits_mail_without_granting_reads`, `direct_thread_agent_policy_and_revocation_do_not_borrow_participant_authority` (`logs/11A-P04-B1-R1-tests.txt`) | Implemented / in review |
| 04F.2 Person writes to agent's address via `request_allowance` from person's units (no owner bypass) | `principal_direct_can_participate`, `routing.rs::{addressed_inbox, authorize_channel, writable_address_directory}`, `inbound_target.rs`, `admission_source.rs` | Person in unrelated unit refused without rule and hidden from `direct_inboxes`, admitted once request rule exists; owner 2 steps above gets no owner bypass on private sub-unit agent; parent head 1 step above admitted by default; public agent stays open | `request_person_requires_allowance_for_private_agent_without_owner_bypass`, `workflow_escalation_agent_actual_admission_selects_one_of_eight_and_ordinary_ingress_keeps_fanout` (`logs/11A-P04-B1-R1-tests.txt`) | Implemented / in review |

## Pre-p04 tests intentionally updated for p04 rule changes

Every pre-p04 test edited in `11A-P04-B1` was updated solely because its prior assertion tested a pre-p04 rule explicitly replaced by Proposals 3–8 (confirmed 2026-12-02) and `11A-P04-D1` rev 2:

1. **04A (`ListManaged` preflight & built-in messaging inspection):**
   - `src/application/workflow/actions/reconciliation/service_tests.rs`: mock `Authorizer` now expects `WorkflowOperation::ListManaged` on the initial `RelatedAssociation::Company` preflight and `WorkflowOperation::Reconcile` on the run's association.
   - `src/adapters/persistence/delegated_administration_boundary_tests.rs` (`delegated_admin_unit_lead_cannot_inspect_root_owned_resources`) and `src/adapters/persistence/workflow/delegated_binding_management_tests.rs`: built-in messaging (`id == company`) admits `AnyUnit` (`04A` #15 / `F1`), while JEV/TypeSafe connections remain company administration and refuse unit leads/root leads.
2. **04B (Spend cap write authority moved to parent manager / company admin for root):**
   - `src/adapters/persistence/workflow/unit_budget_tests.rs` (`unit_budget_authority_follows_the_parents_manager_and_company_admin_for_root`): own head refused write (still reads `states_on`), parent head writes child cap, root lead refused root cap, owner/root admin write root cap.
   - `src/adapters/http/routes/department_workspace_tests.rs` (`department_workspace_captions_and_menus_follow_each_reader`): `"Spend caps"` menu item removed for unit's own lead (`managed`) and `root_lead` (`root`), retained for parent manager (`sub`) and owner/root admin (`root`).
   - `src/adapters/persistence/blueprint_apply_tests.rs`: added `"set_budget"` to refused target-lead ops and added root budget matrix (`root_lead` refused, `admin` & `owner` permitted).
3. **04C (Unified `public.default_unit` replacing `resource_default_unit` and `workflow_creating_department`):**
   - `src/adapters/persistence/department_unit_head_tests.rs` & `src/adapters/persistence/unit_resources_tests.rs`: switched direct SQL calls from `resource_default_unit` to `public.default_unit`; updated `unit_head_matrix_over_holders_and_archived_units` for single non-head placement (`Some(people_id)` while active, `None` when archived).
   - `src/adapters/persistence/knowledge/scope_tests.rs`: single headed unit `a` now wins over an additional non-head Reviewer role on `c` (`Some(a)` instead of `None`).
4. **04D (Run-as desk view enforced at save):**
   - `src/adapters/persistence/workflow/delegated_binding_management_tests.rs`, `src/adapters/persistence/workflow/channel_reply_binding_integrity_tests.rs`, `src/adapters/persistence/blueprint_binding_tests.rs`, `src/adapters/persistence/delegated_administration_boundary_tests.rs`, `src/adapters/persistence/delegated_administration_flow_tests.rs`, `src/adapters/persistence/workflow/delegated_administration_runtime_tests.rs`: each now asserts the `binding.run_as_cannot_see_desk` refusal when `run_as` lacks desk view, then exercises the allowed path with a `run_as` who sees the desk (and `delegated_admin_native_reply_missing_agent_grant_never_enters_the_provider` simulates post-save `run_as` view loss to keep exercising `owned_agent_desk_on`).
5. **04F (Agent direct threads participant/owner only; person writes via `request_allowance` with no owner bypass):**
   - `src/domain/entities/participant/direct_tests.rs` & `src/adapters/persistence/address_tests/ingress.rs`: non-participant teammate refused on agent's direct thread while owner & participant succeed.
   - `src/adapters/persistence/workflow/agent_runtime_tests.rs`: when `Approval::Member` reviews a `RunAssociation::Agent` run, associates the run with a direct thread where `member` is a participant in `thread_principals` so `workflow_follow_reviewer_eligible` admits them under 04F.
   - `src/adapters/persistence/workflow/escalation_agent_binding_tests.rs` (`ordinary`): places the sender in the agent's home sub-unit before testing ordinary direct ingress against the private sub-unit agent (no owner bypass).
   - `src/adapters/persistence/thread/read_tests.rs`: passed `None` for the new 5th `participant` filter argument on `list_threads_updated_after`.

## Review & verification log (`11A-P04-B1-R1`)

- **Frozen artifact digest:** `bf83fa61edf9c0d0bd4df13d70da655fdd9c608c0cc2d68fe156ee70b781c631` (base `2e68653fa10596c9ed36bde81dce037d60a0610a`; exclusions `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`).
- **Evidence manifest:** `logs/11A-P04-B1-R1.evidence.json` (validated via `check-evidence.py --expect-artifact bf83fa61edf9c0d0bd4df13d70da655fdd9c608c0cc2d68fe156ee70b781c631`: 5 PASS, 0 FAIL, 0 NOT EXERCISED):
  - `logs/11A-P04-B1-R1-fmt.txt`: `cargo fmt --check && git diff --check` — PASS.
  - `logs/11A-P04-B1-R1-check.txt`: `cargo check --locked --offline --all-targets` — PASS (0 errors, 0 warnings).
  - `logs/11A-P04-B1-R1-sqlx.txt`: fresh `openbot_p11p04sqlx_mac02` + `cargo sqlx migrate run` + `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` — PASS.
  - `logs/11A-P04-B1-R1-list.txt`: nonzero `--list` count confirmed for all 7 required p04 prefixes (`run_control_` 4, `unit_budget_authority_` 2, `default_unit_` 1, `binding_run_as_view_` 1, `picker_scope_` 1, `agent_thread_view_` 1, `request_person_` 1).
  - `logs/11A-P04-B1-R1-tests.txt`: 31 passed, 0 failed against fresh migrated `openbot_p11p04_mac02_test` (covering all 7 p04 families plus all updated pre-p04 tests; earlier broader sweeps also passed 437 + 1,220 tests across `direct_thread_`, `unit_budget_`, `unit_resource_`, `knowledge_scope_`, `delegated_admin`, `department_workspace_`, `request_relay_`, `unit_head_`, `blueprint_`, `workflow_control_`, `workflow_escalation_`, `action_reconciliation_`, `ui_direct`, `memory_`, `local_agent`, `workflow_tool`, `jev_`, `attention_`, `channel_reply_`).
- **Known/remaining items deferred to p05:** Full-suite gate (`scripts/check.sh`, `scripts/stack-budget.sh`, clippy, browser checks, `trail build`) runs in Phase `11A-P05` Batch `05B`.

## Review & verification log (`11A-P04-B1-R2`)

- **Disposition of `11A-P04-B1-R1` findings (both fixed and verified):**
  1. **`11A-P04-B1-F1` (`public.notification_source_thread_id`):** Fixed `migrations/20260817000000_init_schema.sql:20635-20703`:
     - `'delivery'`: resolves via `workflow_message_destinations` (`thread_id`) and `channel_reply_decisions` + `channel_reply_contexts` (`thread_id`), with fallback to `thread_messages` filtered by `association.channel_id IS NOT DISTINCT FROM delivery.channel_id AND association.principal_id IS NOT DISTINCT FROM delivery.principal_id`.
     - `'decision_reviewer'`: joins `public.workflow_reviewer_notices AS notice` (`notice.id = source_id`) -> `workflow_decisions` -> `workflow_runs`.
     - `'decision_information'`: joins `public.workflow_decision_information_notices AS notice` (`notice.id = source_id`) -> `workflow_decisions` -> `workflow_runs`.
     - `'room_mention'`: reads `addressee.thread_id` from `public.room_message_addressees` (`addressee.id = source_id`).
     - Added end-to-end regression test `agent_thread_view_notification_source_thread_id_and_decision_notifications` (`src/adapters/persistence/workflow/follow_reviewer_tests.rs:398`) covering native `FollowFixture::park` -> `workflow_reviewer_notices` (`decision_reviewer`) + `workflow_decision_information_notices` (`decision_information`) on an agent direct thread -> `notification_worker` -> `list_notifications` BEFORE and AFTER `notification_recheck_membership` for non-owner participants, non-participant admin denial, plus `direct_message`, multi-inbox `delivery`, and `room_mention`; also added `'escalation_notice'` assertion in `src/adapters/persistence/workflow/escalation_agent_guard_tests.rs:521-542`.
  2. **`11A-P04-B1-F2` (`users(run_as) -> companies` lock order on delegated binding/schedule/blueprint saves):**
     - Added `company_level_authority::start_with_accounts` (`src/adapters/persistence/company_level_authority.rs`, sorts & deduplicates `[actor, ..extra]` and locks `users ORDER BY id FOR SHARE` before `companies FOR NO KEY UPDATE`) and `workflow::management::begin_with_accounts` (`src/adapters/persistence/workflow/management.rs`).
     - Updated `BindingLifecycle::save_binding` (`src/adapters/persistence/workflow/bindings.rs:30-42`) to pre-lock `command.state().configuration.run_as().user_id()`.
     - Updated `SchedulePersistence::{create, update, set_enabled}` (`src/adapters/persistence/workflow/schedules.rs:480-595`) via `begin_with_binding_run_as` / `begin_with_schedule_run_as` (pre-reads `run_as_user_id`, locks `[actor, run_as]` sorted before `companies`, with 2-pass retry if a concurrent binding update swaps `run_as`).
     - Added `department::begin_department_write_with_accounts` (`src/adapters/persistence/department.rs:257-280`), `blueprint_apply::run_as_accounts_on` + updated `PostgresBlueprintApply::apply` (`src/adapters/persistence/blueprint_apply/mod.rs:64-118`), and updated `action_account_hints.rs` (`Source::Dispatch.extra` + `blueprint_run_as_hint_on`) for agent `apply_blueprint` invocations.
     - Added competing-claimant test `binding_run_as_view_competing_run_as_user_lock_precedes_company` (`src/adapters/persistence/workflow/delegated_binding_management_tests.rs:505-635`): holds `users(run_as) FOR UPDATE`, spawns `save_binding` and `SchedulePersistence::set_enabled(..., true)` with `actor = owner != run_as = lead`, and verifies `companies FOR NO KEY UPDATE` succeeds without deadlock while the saver is blocked on `users(run_as)`.
- **Frozen artifact digest:** `08e395e805a8b2b96878f88a0bb4a19b0ded17cc9b53991449bcd930461b7c72` (base `2e68653fa10596c9ed36bde81dce037d60a0610a`; exclusions `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`).
- **Evidence manifest:** `logs/11A-P04-B1-R2.evidence.json` (6 PASS, 0 FAIL, 0 NOT EXERCISED):
  - `logs/11A-P04-B1-R2-fmt.txt`: `cargo fmt --check && git diff --check` — PASS.
  - `logs/11A-P04-B1-R2-check.txt`: `cargo check --locked --offline --all-targets` — PASS.
  - `logs/11A-P04-B1-R2-sqlx.txt`: `SQLX_OFFLINE=false DATABASE_URL=postgres://localhost:5432/openbot_p11p04sqlx_mac02 cargo sqlx prepare --check -- --all-targets` (freshly migrated with updated `init_schema.sql`) — PASS.
  - `logs/11A-P04-B1-R2-list.txt`: nonzero `--list` count confirmed for all 7 required p04 prefixes (13 matching tests total, including the new F1 and F2 tests).
  - `logs/11A-P04-B1-R2-tests.txt`: 17 passed, 0 failed against freshly migrated `openbot_p11p04_mac02_test`.
  - `logs/11A-P04-B1-R2-regression.txt`: 122 passed, 0 failed across `notification`, `binding_tests::delegated`, `schedule`, `follow_tests`, and `escalation_recipients::agent_notices`.

## Review & verification log (`11A-P04-B1-R3`)

- **Disposition of `11A-P04-B1-R2` finding (`11A-P04-B1-F3`, test-only; both R1 production defects already resolved in R2):**
  - Fixed `agent_thread_view_notification_source_thread_id_and_decision_notifications` (`src/adapters/persistence/workflow/follow_reviewer_tests.rs:570-725`):
    - Corrected `(thread, viewer)` argument order on `public.notification_target_can_view($1, NULL, $2, $3, $4)` (admin refused; both `member_principal` and `informed_principal` admitted).
    - Fired `notification_membership_recheck` directly on both participants' root `department_members` rows via `UPDATE department_members SET access_level = access_level WHERE company_id = $1 AND root_user_id = ANY($2)` (`rows_affected() == 2`), verified both `decision_reviewer` and `decision_information` remain `'active'`, then removed `informed_principal` from `thread_principals` and re-fired the trigger to prove `decision_information` transitions to `'withdrawn'`.
- **Frozen artifact digest:** `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1` (base `2e68653fa10596c9ed36bde81dce037d60a0610a`; exclusions `plan/11-access-rules/phases/p04/docs`, `plan/11-access-rules/COORDINATION.md`).
- **Evidence manifest:** `logs/11A-P04-B1-R3.evidence.json` (3 PASS, 0 FAIL, 0 NOT EXERCISED):
  - `logs/11A-P04-B1-R3-fmt.txt`: `cargo fmt --check && git diff --check` — PASS.
  - `logs/11A-P04-B1-R3-check.txt`: `cargo check --locked --offline --all-targets` — PASS.
  - `logs/11A-P04-B1-R3-tests.txt`: 17 passed, 0 failed against freshly migrated `openbot_p11p04_mac02_test` (zero production SQL or Rust files changed since R2's validated `sqlx prepare --check` and 122-test regression sweep).
- **Acceptance (`11A-P04`):** Independent Reviewer B (`b2193af6-0aec-4cc2-b353-6ca09a6b8569`, Gemini 4 Neon (High)) returned **PASS** on `11A-P04-B1-R3` at frozen digest `76660f8e793b04c67677b5269ff46f280b4dceea95ed5d7654ad21d9d56e3bd1` (0 open findings). Root recomputed the digest and confirmed exact match. Phase `11A-P04` is **ACCEPTED in phase** (uncommitted pending Phase `11A-P05` completion and explicit user confirmation).
