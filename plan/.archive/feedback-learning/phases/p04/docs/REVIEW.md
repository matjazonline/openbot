# Phase `p04` Review Log

## Gate `FBL-P04-B1-G1` — Architecture Gate

- **Status:** PASS (Round 2)
- **Coordination baseline:** `plan/feedback-learning/phases/p04/docs/logs/FBL-P04-B1-G1-coord-r4.md` (rev 4)
- **Design spec:** `plan/feedback-learning/phases/p04/docs/TASK.md`
- **Reviewer:** Fresh Phase `p04` Reviewer (B) (`aa709e85-a408-494d-8595-b9c1a23af4f0`, Gemini 4 Neon High fallback)

### Review History

- **Round 1 (FAIL — 6 blocking findings, 4 non-blocking notes):**
  - `FBL-P04-G1-F1`: `PreparedTool.origin` (`Option<AgentToolOrigin>`), `'read_skill'` SQL+Rust alias reservation, idempotent `with_skills` stripping/re-injecting `read_skill` and `preamble()` rendering from `self.skills`, `exactness.rs` `ToolAccounting::Configuration` for `ReadSkill`.
  - `FBL-P04-G1-F2`: Unambiguous `slug` identifier for inline/on-demand rendering and `read_skill` lookup.
  - `FBL-P04-G1-F3`: `COALESCE(desk_dept, workflow.managing_department_id, root_dept)` reach anchor (rooms receive no dept/desk skills, step anchor `COALESCE(room.department_id, workflow.managing_department_id, root_dept)`), plus attach-time cross-unit skill visibility guard.
  - `FBL-P04-G1-F4`: Shared layer constraint helper in `update_company_skill_on` (`blueprint_apply`), check ALL `workflow_versions.source` + `workflow_definitions.source` for `skill.too_large_for_step`, and position compaction on attach/detach instead of `MAX(position) + 1`.
  - `FBL-P04-G1-F5`: `actor: Uuid` + `expected_revision_id: Uuid` atomic persistence writes with `CreationProvenance::user(actor)`, explicit `expected_revision_id` multipart field in `bundles.rs::company_replace`, and `BEFORE DELETE` immutability trigger on `skill_revisions`.
  - `FBL-P04-G1-F6`: Access-scoped "Where used" with `hidden_count`, complete SQL `agent_history_preparation_valid` checks for version `11`, and `ModelOnly` assertions in `checkpoint.rs::record_on`.
  - Non-blocking notes 1–4 also incorporated (`provenance.rs:57` copy, `unrestricted_step_body`, existing test updates, archived-owner checks).
- **Round 2 (PASS):** All 6 blocking findings (`FBL-P04-G1-F1`–`F6`) and 4 non-blocking notes verified resolved. Non-blocking implementation reminders adopted: (1) use `<= 128` array bound in `agent_history_preparation_valid` for `items` and `withheld`; (2) `agent_history_preparation_valid` already constrains `selection->>'mode' = 'tools'`, while `ModelOnly` bounds are enforced in `checkpoint.rs::record_on` and `PreparedSkills::validate_for_step`. Cleared for `FBL-P04-B1` implementation.

## Implementation Review `FBL-P04-B1`

- **Reviewer:** Phase `p04` Reviewer (B) (`aa709e85-a408-494d-8595-b9c1a23af4f0`, Gemini 4 Neon High fallback; terminated at acceptance)
- **Round 1 (`FBL-P04-B1-R1`, digest `18f62e8404843edd2b1e68a4317144f0e3157fe4ddade7c5ed1381ca45a126ac`) — CHANGES_REQUESTED (3 blocking findings, 3 non-blocking notes):**
  - `FBL-P04-R1-F1`: `update_company` and `restore_company` omitted `companies FOR NO KEY UPDATE` + member/principal locks (`authority::authorize_person_with_locks`), permitting 4 KiB write skew on concurrent distinct step-skill edits.
  - `FBL-P04-R1-F2`: `list_layer_skills`, `list_workflow_layer_skills`, and `list_attachable_layer_skills` used locking `authorize_target_on` on `GET` reads instead of non-locking `authorize_target_read_on` (`FBL-N001`).
  - `FBL-P04-R1-F3`: `FBL-P04-B1-R1-db-tests.txt` omitted `agent_history_preparation_*` / `doop_agent_*` prepared-format readers and `blueprint_apply` tests.
  - Non-blocking notes 1–2 also applied (mask cross-unit unmanaged desk/dept names in step-attach warnings; HTMX error banners on `ui_move_*_skill`).
- **Round 2 (`FBL-P04-B1-R2`, digest `7aaf00002a4ddacd2f0d50a7520613a9269f8fb774ec2ea41866d3be9adeb98e`) — PASS (ACCEPTED):**
  - All 3 blocking defects verified resolved (including new concurrent `Barrier` test `layer_skill_concurrent_step_skill_edits_serialize_against_4kib_write_skew` and 124/124 focused DB tests passing on fresh migrated DB `open_bots_learning_p04`).
  - Both evidence checkers (`check-evidence.py` and `scripts/check-workflow-evidence.py`) verified `FBL-P04-B1-R2.evidence.json` (`6 PASS`, `1 NOT EXERCISED` per `FBL-N002`).

