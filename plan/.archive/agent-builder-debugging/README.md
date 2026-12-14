# Agent Builder debugging

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Why

A Builder run failed (`terminal: agent.budget`) and nothing outside the database said why. The
request was "create 'test' department with desk that includes agent which tells current/today
date". What happened:

1. `draft` attempt 1 timed out at the 60 s step deadline (`retryable: workflow.operation_deadline`).
2. Attempt 2 resumed the same checkpoint and spent the step's last model calls
   (`policy.model_calls: 8`), ending in `terminal: agent.budget`.
3. Six of the eight calls went to `plan_blueprint`, five of which came back `blueprint.invalid`.
   The model guessed the document shape and learned it one serde error at a time:
   `desks[0].agent` → `bindings[0].agent` → `responder: "date-teller"` → `responder` missing
   `reply` → `template: "autonomous-response"` (a string where `{name}` is expected). Its fifth
   document would also have been refused for naming both `responder` and `template`.

The causes:

- **The model is never told the document format.** The three blueprint tools get the fallback
  description `"Workflow tool <name>"` (`src/application/workflow/agent_context.rs:91-115`), and
  `document` is declared `{"type":"object"}` (`src/application/workflow/provisioning_blueprint.rs:277`).
  `read_unit_blueprint` on a unit with no desks returns no binding to copy, and
  `available.templates` lists ids without saying how a binding names one.
- **Nobody can see the tool trail.** The arguments and results are saved in
  `task_harness_runs.checkpoint` (`turns[].calls[].arguments`, `invocations[].result`), but the
  step page shows only tool names and provenance (`src/adapters/http/pages/workflow_runs/provenance.rs:159`),
  and no agent tool reads another run.
- **The conversation records nothing.** The thread holds only the user's message: the failed run
  wrote no entry, so the person and the Builder's next turn both see silence.

## Phases

| # | File | Outcome |
| --- | --- | --- |
| 01 | [01-blueprint-format-for-the-model.md](01-blueprint-format-for-the-model.md) | The model is told the document format, with an example that a test keeps valid; invalid documents name the expected shape. Removes this failure's cause. |
| 02 | [02-step-tool-calls.md](02-step-tool-calls.md) | One bounded, access-checked read of a step's tool calls, shown on the step page. |
| 03 | [03-run-diagnostics-tool.md](03-run-diagnostics-tool.md) | A read-only `read_run_diagnostics` built-in, granted to the Builder, over the same read. |
| 04 | [04-failure-note-in-thread.md](04-failure-note-in-thread.md) | A failed run leaves a `system_event` entry in its thread naming the step, code and last tool error. |

01 stands alone and ships first. 03 depends on 02's read. 04 is independent of 02–03.

## Not in scope

- Raising `model_calls` or the step deadline. That hides the guessing instead of removing it (see
  "A raised limit must leave something that fails" in `AGENTS.md`). Revisit only with evidence
  from runs after 01, and then name what fails early instead.
- A full JSON Schema on `document`. It changes the built-in provisioning snapshot that
  `is_trusted_provisioning_snapshot` compares (`src/application/workflow/provisioning.rs`), and
  there is no schema generator in the tree, so it would be a hand-kept copy of the serde types.

## Verification

Each phase lists its focused checks. After the last phase, run the full gate once:

```sh
./scripts/check.sh
./scripts/stack-budget.sh
```

`check.sh` covers formatting, clippy, offline compilation, migrations, `cargo sqlx prepare
--check`, and the database-backed suite on a database it creates. Record each command and its
result in the phase file that finishes the work; name any check that could not run, and do not
report full verification without it.
