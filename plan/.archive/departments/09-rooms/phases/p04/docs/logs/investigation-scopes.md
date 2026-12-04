# p04 investigation: run scopes and resource reach for room turns (Explore, 2026-11-26)

Conclusion: room turns already pass the room's unit (channel `department_id`) to `run_scopes` via the desk path
(`room_turns.rs:229-259` → `admission.rs:11-104` → `admission_write.rs:80` `capture_on` → `run_scopes.rs:89-120`
`chain_on(desk=room)` → `workflow_target_departments` desk branch). Base and every agent's write unit = room unit;
personal row = agent principal; lead-report reads from lead roles anywhere (`run_scopes.rs:141-168`). Role context,
workflow resource reach (`resources.rs:134-142`) and the budget check (`admission_write.rs:88`, `unit_budgets.rs:205`)
also use the room unit.

GAP (04A.2): the agent's own resources are judged from the agent's placements, not the run's unit:
`agent_manifest/capture.rs:88-108` → `check_agent_model_reach_on` (`unit_resources.rs:323-357`) and
`check_agent_reach_on` (`:360-421`) use SQL `agent_reaches(company, agent, unit)` (migration 16017-16035), never the
room/desk. Test `unit_resource_selection_admission_agent_two_placements_reach_both_on_any_desk`
(`autonomous_agent_admission_tests.rs:637`) asserts this "whichever desk". At use: only native rechecks
(`local_agents/native.rs:26,114`); model key fetched by provider only (`company.rs:736-752`).
Reach SQL: `unit_reaches(company,start,unit)` (16001-16014) = unit is start or ancestor; refusal
`AppError::ResourceOutsideUnit` (`app_error.rs:188-217`), codes `admission.resource_outside_unit` etc.
Workflow slot connections from the run's unit: `admission.rs:75-86` (`association_reach_on`, `check_readiness`
`resources.rs:200-305`, `check_connection_unit_on` 163-198), `agent_manifest/capture.rs:41-52`; unslotted HTTP
`http.rs:35-63`, at use `http_runtime.rs:166-170,241-245` via `run_reach_on` (sealed scope rows). No unit recheck at use
for slot-bound connections (`http_runtime.rs:172` only `policy_on`).
Ownership move: `unit_resources.rs:85-141` `move_resource_on`, `:147-170` `move_model_connection_on`; tests
`autonomous_agent_admission_tests.rs:347,731`, `binding_tests.rs:583`, `http_tests.rs:1051,1177`,
`local_agent_tests.rs:512`, `native_mcp_tests.rs:343`, `native_tests.rs:490`, `delegated_agent_management_tests.rs:1244`.

Schema: `workflow_run_scope_snapshots` (21302-21312), `workflow_run_scopes` (21314-21340: acting_principal_id NULL =
base; access read/write/personal; write only on own unit), guards 21368-21503 (immutable, ≤256 reads per actor).
Readers: `rows_on` (memory), `knowledge_units_on`, `context_on` (agent history preparation), `run_reach_on`,
`unit_budgets.rs:205-213`, `goal_rollup.rs:55`, SQL `attribute_model_usage` (~16039: model spend → write unit).
Tests to mirror: `run_scope_admission_tests.rs:247` (`memory_scope_admission_same_agent_on_two_desks_keeps_their_local_units_separate`),
`:151`, `:313`; `scopes_tests.rs`; room fixtures `room_tests.rs:42`, `room_turn_tests.rs:44,107,199,259`.
