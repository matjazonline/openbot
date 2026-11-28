# p04 investigation: token reservation, usage attribution, model paths (Explore, 2026-11-26)

Owner: `checkpoint_models::reserve`/`settle` (`persistence/workflow/checkpoint_models.rs:16-38`, `reserve_on` 63-143:
authority locks → admission_replay 181-219 → Mutation::Reserve (per-step) 101 → `token_budget::lock_on` 102 → refusal
103 / model-call exhaustion 106 → requires_approval park 111-127 → charge receipt `model.<request_id>` 162-179 →
`persist_checkpoint_usage_on` (inserts `model_usage_calls`) 131 → persist_on 132-137; `settle_on` 221-279 (lock root
243/247)). Ledger `model_usage/mod.rs:8-96`. Root reader `token_budget.rs` (RootTokens 26-52; `read_scope` 120-157:
locks `workflow_root_budget_usage FOR UPDATE`; usage = settled actual + unsettled reserved by root_run_id).
Per-step ceiling `RigExecutionPolicy` (`services/harness/runs/state.rs:17-62`; reserve 549-581 → `agent.budget`
terminal). Root: model-call count hard via receipts (default 1,000); token allowance optional `token_policy` and SOFT
(parks for approval). Ambiguous failures stay charged at reserved (`state.rs:84,271-303`; root keeps unsettled at
reserved `token_budget.rs:140-146`, migration 11841-11844). Retries: new generation, new request id/reservation/receipt;
old reservation stays unsettled → no free allowance. No reaper settles stale `model_usage_calls`.
Tables: `workflow_run_budgets` 5951-5957 (trigger 765-779: root = self, child copies parent root),
`workflow_root_budgets` 5935-5944, `workflow_root_budget_usage` 5888-5899, receipts 5274-5300 (debit 560-592),
`model_usage_calls` 11478-11515 (+`goal_unit_id` 21801), token decisions 11657-11911 (`require_workflow_token_progression`
11824-11848 + progression triggers 11850-11911), `guard_harness_model_owner` 1675-1725, checkpoint ≤16 reservations 4616.
Attribution: `attribute_model_usage` (16039-16054): unit_id = base write scope row (room unit for room turns, fixed);
goal_unit_id = run's. Unit caps `unit_budgets`/`unit_spend` 16058-16082, `charge_unit_spend` 16089-16158 (on settle,
unit + ≤8 ancestors, day/month); goal `goal_spend` 21804-21812. Checks at admission only: `unit_budgets.rs:205-273`,
from `admission_write.rs:86-93` (room turns use it) and `children.rs:360-370`.
Paths: rig loop fully owned (`rig/execution.rs:166-233`, input estimate 1 byte/token 191-201); Jev/typesafe partly
(`jev_runtime.rs:171-291`: root gate + receipt + own usage row, no per-step token policy); **`local_agent.run` reserves
no tokens** (`application/local_agents/workflow/mod.rs:60-69,128`; usage later in `local_agent_operations.measured_usage`);
**native MCP ingress = separate root, no unit cap** (`native_mcp/mod.rs:130-183`); child runs share parent root
(`children.rs:537-562`); channel.call child shares caller root, destination cap checked (`children.rs:297-371`);
classifier not workflow-owned; knowledge/memory are not model calls.
Attach point: room turns are separate roots (`admission_write.rs:41,163-165`); run→discussion via `room_turns.run_id`
(unique) written by `activate_on` after the run/root rows. Natural hook: discussion-keyed usage row reached by
root → room_turns.run_id → discussion_id; lock next to `token_budget::lock_on` in reserve/settle and Jev admission;
refuse (not park); mirror in `require_workflow_token_progression`; refuse `local_agent.run` and native MCP launched
from a room turn. No `(company_id, root_run_id)` index on `model_usage_calls`.
