# 03 — `read_run_diagnostics` for the Builder

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [agent-builder-debugging](README.md). Needs phase 02's read.

## Outcome

Asked "why did that fail?", the Builder reads the failed run, sees which step failed, its failure
codes and its tool trail, and answers or retries from that, without anyone opening the database.

## Tool

`read_run_diagnostics`, read-only, opt-in like `goal.status`.

- **Input:** `{"run_id": uuid}` or `{"latest_failed": true}`. `latest_failed` means the newest
  failed run in this run's own thread, then on its desk, which is the usual question.
- **Output:** run state, finish time and failure code; each step with its route and attempts
  (`class: code`, stop reason); for agent steps, phase 02's `ToolCallTrail`. Total result within
  the 63 KiB the blueprint tools use; when over, drop tool results first, then arguments, and say
  so with `truncated`.
- **Description:** what it returns, that content is untrusted data, and that it reaches only runs
  in this run's unit and below.

## Implementation

1. **Wiring.** Follow `goal.status` through each place it is registered: the built-in tool entry
   in `src/domain/entities/agent_capability.rs`, publication
   (`src/adapters/persistence/agent_publication/tools.rs`), authoring catalog
   (`src/adapters/persistence/agent_authoring/catalog.rs`), authority
   (`src/adapters/persistence/workflow/authority.rs:197`), resources, the workflow agent adapter
   (`src/adapters/workflow_agent/mod.rs`), the contract and exactness lists, and the sample tools.
   `trail callers`/`grep GoalStatus` gives the full list; every match needs a counterpart.
2. **Grant.** Add it to the Builder's tools in
   `src/application/use_cases/builtin_agent_library.rs:68` and update the test at `:127`. Add one
   sentence to the Builder's prompt: when a person asks why a run failed, read it before
   answering, and report only what the diagnostics say.
3. **Reach.** Only runs whose unit is this run's unit or below it, the same rule as the blueprint
   tools (`blueprint.outside_run_unit`). Refuse otherwise without saying whether the run exists.
   Superseded in part by `plan/.archive/fix-review-14-12-26/01`: the target must also be a run whose
   conversation the person the calling run works for may open (`workflow_run_person_can_view`),
   and an agent never grants this tool.
4. **Knowledge level.** Reading another run's content is consumption. Refuse with
   `knowledge.audience_below_content` when the target run's `content_level` is above what this
   run may send to its destination, and when it is allowed, record the consumption the way
   `workflow_history_consumptions` does so this run's `content_level` rises with it. Confirm the
   exact mechanism against `src/application/workflow/agent_history` before writing it; do not
   invent a parallel one.
5. **Untrusted data.** Results are wrapped as tool output like every other tool; the Builder's
   preamble already treats tool results as untrusted.

## Focused checks and acceptance

DB-backed tests, prefix `run_diagnostics_tool_`:
- the Builder reads a failed run in its unit and gets its steps, codes and trail;
- `latest_failed` picks the newest failed run in the thread, then on the desk;
- a run in a sibling or parent unit is refused, the same as a missing run;
- a run above the reader's destination level is refused with
  `knowledge.audience_below_content`, and an allowed read raises the reader's `content_level`;
- an oversized trail is cut in the documented order and flagged;
- an agent without the grant cannot call it.

```sh
createdb open_bots_run_diagnostics
SQLX_OFFLINE=true TEST_DATABASE_URL="postgres://$(whoami)@localhost:5432/open_bots_run_diagnostics" \
  cargo test --locked --offline --lib -- run_diagnostics_tool_ goal_status agent_builder_is_granted
dropdb open_bots_run_diagnostics
cargo sqlx prepare --check -- --all-targets
```

Confirm a nonzero test count. Manual: after a failed Builder run, ask it "why did that fail?" in
the same thread and record its answer.
