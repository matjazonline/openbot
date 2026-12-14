# 04 — Leave a failure note in the thread

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [agent-builder-debugging](README.md). Independent of 02–03.

## Outcome

When a run that answers in a thread fails, the thread gets one `system_event` entry saying so:
the step, the failure code, and the last tool error when there was one. The person sees the
request went nowhere, and the agent's next turn sees why in its history.

Today the thread of the failed run holds only the user's message.

## Implementation

1. **Where.** Write the entry in the same transaction that makes the run `failed`
   (`settle_run` in `src/adapters/persistence/workflow/recovery.rs:258`, and the guard and
   cancellation paths that set `failed`). Only for runs with a `thread_id`, and only for the root
   run: a failed child is reported by its parent.
2. **What.** A short system message, e.g.
   `Run failed at step draft: agent.budget. Last tool error: plan_blueprint blueprint.invalid —
   unit.units[0].desks[0].bindings[0].template: expected struct TemplateBindingSpec.` Built from
   `task_attempts.workflow_failure_code` and the last error result in the step's checkpoint,
   bounded (start at 1 KiB). Write it through the thread port with `MessageRole::System`, which
   maps to `ThreadEntryKind::SystemEvent` (`src/application/ports/thread/message_write.rs:142`).
3. **Knowledge level.** The tool error text is run content. Include it only when the thread's
   audience may see the run's `content_level`; otherwise write the step and code only.
4. **History.** Confirm whether `system_event` entries reach an agent's selected history
   (`src/application/workflow/agent_history`). If they do not, decide in this phase whether to
   include failure notes there; the person-facing note ships either way.
5. **Retry.** A run retried and failing again gets a second note; a retried run that succeeds
   leaves the earlier note as it is.

## Focused checks and acceptance

DB-backed tests, prefix `run_failure_note_`:
- a root run with a thread that fails writes exactly one `system_event` with step and code;
- the last tool error appears when present and the audience may see it, and is omitted otherwise;
- a run without a thread, and a failed child, write nothing;
- a retry that fails again writes a second note;
- concurrent failure settlement and cancellation of the same run write one note between them
  (competing claimants, per `AGENTS.md`).

```sh
createdb open_bots_failure_note
SQLX_OFFLINE=true TEST_DATABASE_URL="postgres://$(whoami)@localhost:5432/open_bots_failure_note" \
  cargo test --locked --offline --lib -- run_failure_note_ workflow::recovery
dropdb open_bots_failure_note
cargo sqlx prepare --check -- --all-targets
```

Confirm a nonzero test count. Then run the full gate in the [README](README.md#verification).
