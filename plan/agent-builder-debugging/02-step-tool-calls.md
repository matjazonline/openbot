# 02 — Show a step's tool calls

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [agent-builder-debugging](README.md). Phase 03 reuses the read built here.

## Outcome

A person who may read a step's content sees each of its tool calls in order, with arguments and
result, on the step page, without database access.

## Implementation

1. **Read.** Add `ToolCallTrail { calls: Vec<ToolCallEntry>, truncated: bool }` to
   `src/application/workflow/run_views.rs`. An entry has the turn and ordinal, `tool_id`, the
   invocation state, `arguments` and `result`, each cut to a byte bound with a flag when cut.
   Load it in `step_view` (`src/adapters/persistence/workflow/run_views.rs:517`) from
   `task_harness_runs.checkpoint` for the execution, joining `turns[].calls[]` to
   `invocations[]` by `invocation_id`. Do the cutting in SQL so a large checkpoint never leaves
   the database whole; put the query beside the existing checkpoint reads in
   `run_view_calls.rs` and follow `src/adapters/persistence/AGENTS.md` for the column list.
2. **Bounds.** At most `MAX_STEP_ITEMS` entries (oldest first) and a per-value bound (start at
   4 KiB each for arguments and result), setting `StepView.truncated` when either cuts. A
   blueprint document may be 64 KiB, so the page must say when it shows a prefix.
3. **Access.** The trail is step content: it is empty and not loaded when
   `payload_restricted` is set, exactly like frozen inputs and committed output. No new
   permission.
4. **Page.** In `src/adapters/http/pages/workflow_runs/step.rs`, after "Output", add a
   "Tool calls" section: one row per call with the tool name, state, and the arguments and
   result in the same `json_preview` disclosures the inputs and output use. An error result
   shows its `code` and `message` in the row without opening it.

## Focused checks and acceptance

DB-backed tests, prefix `run_step_tool_calls_`:
- a checkpoint with calls and results renders them in order, with errors visible;
- a call with no result yet shows its state;
- an argument over the bound is cut and the page says so;
- more than `MAX_STEP_ITEMS` calls sets `truncated`;
- a viewer for whom `payload_restricted` is set gets no trail and the query is not run.

```sh
createdb open_bots_step_tool_calls
SQLX_OFFLINE=true TEST_DATABASE_URL="postgres://$(whoami)@localhost:5432/open_bots_step_tool_calls" \
  cargo test --locked --offline --lib -- run_step_tool_calls_ workflow_runs::
dropdb open_bots_step_tool_calls
cargo sqlx prepare --check -- --all-targets
```

Confirm a nonzero test count. Manual: open the failed run's `draft` step and confirm the five
`plan_blueprint` documents and their refusals are readable.
