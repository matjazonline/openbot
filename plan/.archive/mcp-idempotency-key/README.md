# Send a stable idempotency key with every external write

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Status: batches 1–2 implemented 2026-12-15 (proposed 2026-12-14); batch 3 skipped; archived 2026-12-21.
[Fix-review 05](../fix-review-16-12-26/fix-05-mcp-idempotency-key.md) later gave each round and child call
its own key and stored the exact key on the dispatch (`workflow_action_dispatches.provider_key`),
so the "computed, not stored" note below is superseded.

Raised by the bizi44 Meta ads plan, which had to invent a
`client_key` argument on every write tool because openbot sends none. The fix is generic: any MCP
server (and, in batch 3, any HTTP API) gets the same key for the same logical write, so it can
deduplicate without a per-integration convention.

## Implementation record (2026-12-15)

Batches 1 and 2 are implemented; batch 3 is not (see below). Where the build differs from the
decisions, the reason is given here and the decisions below are left as written.

- **Lineage root:** `workflow_runs.lineage_root_run_id` is written only by the BEFORE INSERT
  trigger `workflow_lineage_root` (`set_workflow_lineage_root()`), not by admission code, so every
  insert site, including test fixtures, gets it from one place. `preserve_workflow_parent` keeps
  it immutable.
- **Provider key is computed, not stored:** `provider_key()` (`actions/provider_key.rs`) runs at
  dispatch in `provider_on` (`persistence/workflow/action_receipts.rs`) from the run's lineage
  root and workflow, the execution's step and the frozen action, all immutable. It is not stored
  on the intent: the intent table has many raw writers and its key column is bound to the intent
  key by constraint, and a stored copy would add nothing a recomputation cannot give.
- **D2 inputs:** the target and tool name stand in for the "contract signature", and an agent
  call is identified by the agent alone. A re-reviewed tool policy or a republished agent revision
  between an original and its rerun must not change the key.
- **D5:** the author key travels on the frozen `ActionRequest` (`idempotency`), is part of the
  operation digest, and is validated by the `mcp.call` contract (1–128 visible ASCII).
- **MCP port:** `McpSession::call_keyed` carries the key; `call` is a convenience for keyless calls
  (reads and adapter-registered integrations). `McpCall::invoke` sends the dispatch key.
- **Not done, with reason:** the workflow sample runner does not show the key it would send.
  Samples intercept every write before any server is contacted, so there is no request to
  compare it with.
- **Tests through production entry points** (`mcp_idempotency_tests.rs`): reruns go through the
  run page's rerun handler (`rerun_for_tests`, beside `page_for_tests`); two fires of one schedule
  go through `ScheduleMaterializer`. A rerun with changed input is admitted with `rerun_of`
  directly, because the run page always reruns with the original's input.
- **Batch 3** (HTTP header) is skipped: no HTTP integration needs it yet.
- **Trigger fallback:** when a parent or rerun original is missing, the trigger keeps the row's
  own id rather than raising, so the immediate foreign keys (`workflow_parent_execution_fk`,
  `workflow_rerun_original_fk`) still report the refusal. One test inserts a child run with
  triggers off (`relay_level_carry_tests.rs`) and now copies the parent's lineage root itself.

### Verification (2026-12-15)

`scripts/check.sh` on the verifying machine (macOS, with `npm ci` and the plugin's test build):
- Passed: formatting, patch whitespace, transport boundary and its regression tests (ripgrep
  with PCRE2), workflow-sample and integration boundaries and docs, offline compilation, Clippy,
  migrations on a fresh database, SQLx metadata, compile tests, conformance inventory, plugin
  tests and guards, ignored browser fixture producers, lease and blueprint-hold budgets.
- Database-backed suite: 6051 passed, 1 failed. Stack budget: 6050 passed, 2 failed; the
  script reports neither as a stack failure.
  - `room_budget_history_with_little_left_carries_only_the_newest_exchanges_that_fit` fails the
    same way on the unchanged base commit e025cf0a.
  - `cloudroom_e2e_cut_points_reconstruct_server_plugin_and_workers_without_blind_native_retry`
    timed out (`Elapsed`) only in the stack-budget pass, under load. It passed in the main suite
    and alone.
- Failed for reasons outside this change:
  - Generated CSS differs from `assets/app.css` on the unchanged base commit too.
  - The reproducible package gate requires the pinned Node runtime (24.21.0; the machine has 26).
  - Query statistics: `pg_stat_statements` is not preloaded.
  - No Docker, no `vector` extension and no sandboxed Chrome, so the image, memory,
    attribution and Doop gates could not run.
- Frontend and browser protocols did not run: the Playwright Chromium download never completed
  on that machine. This change touches no frontend code or markup.

## What exists today

- Every action intent has a key, `workflow-action:v1:<operation digest>`
  (`src/application/workflow/actions/service.rs:75`). The operation digest covers the run and
  execution scope (`actions/freeze.rs:27-31`), and the init migration requires the key to be
  unique per company and equal to that formula (`workflow_action_intents_check`,
  `workflow_action_intents_company_id_idempotency_key_key`). It identifies one intent in one
  run; it cannot be shared by a rerun.
- The transport only receives a key through `ProviderInvocation` when a trusted
  `ProviderReplayContract` with `ProviderIdempotency` recovery is registered
  (`actions/replay.rs:70-100`). Nothing in production registers one, and MCP operations are
  forced to `Reconcile` recovery (`src/application/workflow/mcp.rs:90,122`). `McpCall::invoke`
  ignores its `ProviderInvocation` (`src/application/workflow/mcp_runtime.rs:342`).
- `McpSession::call` builds `CallToolRequestParams` with no `_meta`
  (`src/adapters/mcp/mod.rs:195-208`). rmcp 1.8.0 supports `_meta` on that type.
- Explicit `mcp.call` steps and agent MCP tool calls both become an `ActionRequest` and reach the
  same `McpCall::invoke` (`src/adapters/persistence/workflow/mcp_runtime.rs:95-135`).
  Integration-backed MCP calls go through `src/adapters/integrations/execution/mcp.rs:183`.
- A rerun is a new top-level run with `rerun_of_run_id` set to a top-level original
  (`check_workflow_rerun_original`, `admission_replay.rs:71-83`). A retry
  (`POST /workflow-runs/{run_id}/retry`) resumes the same run and refuses a failed MCP step.

So reruns, the only way to redo a failed MCP write, reach the server with nothing that links them
to the original attempt.

## Decisions

- **D1. Two keys, two jobs.** The intent key stays as it is: it identifies one intent and its
  constraints stay. A new **provider key** identifies one logical write across a rerun lineage. It
  is stored on the intent, is not unique (an original and its rerun share it), and is what the
  transport sends.
- **D2. Derivation.** `provider key = "openbot-write:v1:" + sha256(canonical {company, lineage
  root run, workflow id, step id, origin, target, contract signature, argument digest})`.
  - *Lineage root*: a top-level run is its own root; a rerun takes its original's root; a child
    run takes its parent's root. Stored on `workflow_runs` at admission, immutable.
  - *Origin*: the workflow step, or the agent binding and tool for an agent call (the same
    origin the intent already freezes).
  - Consequence, documented: within one lineage, the same step sending the same arguments to the
    same tool is one logical write. A rerun that sends the same arguments gets the server's
    earlier answer; a rerun whose arguments changed is a new write. Every new schedule fire or
    message is a new lineage.
- **D3. Sent on writes only.** MCP operations with `effect: write` carry the key; reads do not.
  openbot's own recovery does not change: MCP stays `Reconcile`, and an uncertain call is still
  never resent automatically. Sending a key is not a claim that the server honours it.
- **D4. Wire format.** `tools/call` `params._meta["openbot/idempotency-key"]` (user, 2026-12-14).
  The `openbot/` prefix follows MCP's `_meta` naming rules (labels, then `/`; `mcp` and
  `modelcontextprotocol` labels are reserved). Carrying the key as a tool argument or an HTTP
  header was ruled out: an argument means editing reviewed arguments and a per-server convention,
  and a header is lost outside Streamable HTTP and rarely reaches the tool handler.
- **D5. Author override (batch 2).** `mcp.call` gains an optional `idempotency_key` binding
  (string, 1–128 visible ASCII). When present, the provider key is
  `"openbot-write:v1:" + sha256({company, target, contract signature, author key})`, so a
  business key (for example an ad id plus a schedule slot) deduplicates across lineages too. The
  author string itself is never sent, so it cannot leak business data or collide across tenants.
  Agent tool calls use D2 only.
- **Out of scope, with reason:**
  - *Automatic resend of uncertain MCP calls* (`ProviderIdempotency` recovery for MCP). A
    company-configured server's promise to honour the key is a label nothing verifies; the
    existing contract requires trusted registration. Revisit together with an evidence verifier.
  - *Integration-backed MCP* (`integrations/execution/mcp.rs`). Those operations are
    adapter-registered with their own recovery; add the key there only if an integration needs it.

## Batch 1: provider key for MCP writes

1. Schema (edit the init migration in place): `workflow_runs.lineage_root_run_id uuid NOT NULL`
   (self for a top-level original; a check that a rerun's and a child's equal their original's
   or parent's), and `workflow_action_intents.provider_key text NOT NULL` with a format check.
2. Admission sets the lineage root for originals, reruns and children. One constructor computes
   it; find every insert into `workflow_runs` with `trail grep` and the column list in SQL text,
   not by following one admission path.
3. Freeze computes the provider key (D2) next to the operation digest; restore recomputes it and
   rejects a stored value that differs. One function builds it; persistence only stores it.
4. `ProviderInvocation` carries the provider key for every write, independent of the replay
   contract. `McpSession::call` takes it (`Option`) and sets `_meta`; update the worker, test
   sessions and the change-watcher mock to state their behaviour explicitly.
5. Regenerate `.sqlx/`.

Tests:
- Unit: derivation is stable for identical inputs and changes with each component; lineage
  root rules.
- Database-backed, through production entry points: a workflow `mcp.call` and an agent MCP tool
  call against the scripted MCP test server (`mcp_test_support.rs`) record `_meta` with the key;
  a read sends none; a run that fails after an uncertain write, then a rerun started through
  `/ui/workflow-runs/{run_id}/rerun`, sends the same key; a rerun with changed input sends a
  different one; two schedule fires send different keys.
- Two competing claimants for the same rerun's step still produce one `tools/call`.

Focused checks: `cargo fmt --check`, `cargo build --locked --offline`, the `mcp_*` persistence
and adapter suites, admission and rerun suites, `cargo test --locked --offline --test
source_modules` if files move, `scripts/transport-boundary-check.sh`.

## Batch 2: author override on `mcp.call`

1. Registry and compiler: optional `idempotency_key` string binding on `mcp.call`, validated at
   compile time when literal and at preparation when bound.
2. Freeze uses D5 when present. The workflow sample runner records the key it would send.
3. Docs: `docs/workflow-language-v1.md` (`mcp.call` row and the MCP paragraph) and
   `docs/rig.md` (Company HTTP MCP) describe the key, its scope, that servers may ignore it, and
   that openbot still never resends uncertain calls.

Tests: compile diagnostics for a bad key; two lineages with the same author key send the same
provider key; different companies with the same author key do not. Focused checks as batch 1 plus
`scripts/workflow-sample-boundary.py`.

## Batch 3 (optional): HTTP operations

Registered HTTP operations gain an optional `idempotency_header` (for example `Idempotency-Key`),
reviewed with the operation. When set, `http.request` and agent HTTP tools send the provider key
in that header. Decide whether to do this when a concrete HTTP integration needs it; until then
skip it and say so in the release note.

## Final gate

Formatting, offline compilation, Clippy, migrations on a fresh database, the full
database-backed suite, `scripts/stack-budget.sh`, and every gate in `scripts/check.sh` for the
paths touched. Record commands and results; report any check that could not run.
