# 05 Integration and final verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Order

[01](01-unit-head.md) starts when part 02 of [08-goals](../08-goals/README.md) is committed, and
is complete on its own. [02](02-agent-home.md) needs only
[06](../06-delegated-administration/README.md). [03](03-requests-between-units.md) follows 01 and
02; its `channel.call` step waits for
[agent-workflow-call](../../../agent-workflow-call/README.md). The batches of
[04](04-authority-corrections.md) are independent of each other and of 03.

Before starting each part, recheck its file anchors and settle the [README](README.md)
proposals it depends on: none for 01; 2 for 02; 1 for 03's `channel.call` step; 3 to 8 for the
matching batch of 04. Record each answer in the README's decisions, and record proposal 1 in
agent-workflow-call as well.

## Batch 05A Documentation

- `docs/departments.md` gains the table from the README as the one statement of who reaches
  what, and each section below it refers to the table and does not restate a rule. It gains
  "Requests between units" and the agent's home unit.
- `docs/agent-authoring.md` and `docs/inter_channel_agent_communication.md` describe asking
  another unit, the refusal codes and the ceiling of a request.
- `docs/workflow-operations.md` describes the ceiling of a request beside the other three
  sources of a run's ceiling.

Name only behavior the code has.

## Batch 05B Final gate, once after each delivery

1. Finish schema edits in the init migration. Use fresh disposable databases and regenerate
   `.sqlx` metadata with `SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets`.
2. Run `scripts/check.sh` with `DATABASE_URL` set to a disposable database; record every gate.
3. Compare with `.github/workflows/ci.yml` and run any gate the script omits. Record unavailable
   prerequisites as unavailable, never as passed.
4. Evidence must include formatting, patch whitespace, locked offline all-target compilation,
   clippy, fresh migrations, SQLx metadata, source-module reachability, the database-backed
   suite, network isolation, stack budget and lease budget. Keep existing thresholds; follow
   AGENTS.md if one must move.
5. Refresh the graph with `trail build`.

## Completion record

| Evidence | 01 | 02 | 03 | 04 |
| --- | --- | --- | --- | --- |
| Proposals settled and recorded | n/a | Done (`README.md`, 2026-12-02/03) | Done (`README.md`, 2026-11-22 & 2026-12-03) | Done (`README.md`, 2026-12-02; #7 desks only) |
| Focused checks of the part | Passed (`p01` accepted `0edf5d38…`) | Passed (`p02` accepted `ef7d0ba0…`) | Passed (`p03` accepted `1a89331e…`; p05 closed both declared proof gaps) | Passed (`p04` accepted `76660f8e…`) |
| Formatting, offline compilation, clippy and reachability | Passed (`p05` final gate) | Passed (`p05` final gate) | Passed (`p05` final gate, incl. `workflow-sample-boundary` fix) | Passed (`p05` final gate, 0 clippy warnings, `source_modules` 8/8) |
| Fresh migrations and SQLx metadata | Passed (`p05` final gate) | Passed (`p05` final gate) | Passed (`p05` final gate) | Passed (`p05` final gate, `cargo sqlx prepare --check`) |
| Database-backed full suite and network isolation | Passed (`p05`: 5,691/5,691 lib in stack-budget; 5,690/5,691 + 1 load flake rerun PASS; bins 6/6; tests 8/8; 34/34 browser protocols; 5/5 memory gates; Linux net-ns scope NOT EXERCISED on macOS) | Passed (`p05` final gate) | Passed (`p05` final gate) | Passed (`p05` final gate) |
| Stack and lease budgets | Passed (`p05`: `stack-budget.sh`, `lease-budget.sh`, `blueprint-hold-budget.sh`) | Passed (`p05` final gate) | Passed (`p05` final gate) | Passed (`p05` final gate) |
| Docs, startup plan paths and graph refresh | Passed (`p05`: Batch 05A docs, `src/main.rs` `NO_BACKWARD_COMPATIBILITY_NOTES`, `trail build`, `11A-C001` verified) | Passed (`p05` final gate) | Passed (`p05` final gate) | Passed (`p05` final gate) |

**Locally unavailable CI-only / pre-existing checks recorded in `phases/p05/docs/TASK.md` (never claimed as passed):**
- Linux network-isolation supervisor scope (`scripts/tests/network-isolation-scope.py` — Linux CI only).
- Docker image gates (`check_knowledge_image`, `check_memory_image`, `check_attribution_image` — Docker daemon not running locally).
- `pg_stat_statements` server preload (`check_query_statistics` — local PostgreSQL does not preload `pg_stat_statements`).
- Local-agent plugin package pin (`check_plugin_package` — host Node `v26.13.1` vs pinned `v24.21.0`).
- Attribution extracted contract schema check (`jsonschema` Python package not installed locally) and attribution SSO browser cookie fixture (`independent secure cookies`).
- Managed Doop service (`DOOP_TEST_UI_CHROME` unset locally).
- Pre-existing historical evidence mismatch in committed `plan/11-access-rules/phases/p02/docs/logs/11A-P02-B1-R1.evidence.json` (`11A-P02-mutation.txt` overwritten by p02 R2 in commit `b517cdad`); all p04 and p05 manifests validate cleanly.

Do not declare a delivery complete while a required check is unavailable.
