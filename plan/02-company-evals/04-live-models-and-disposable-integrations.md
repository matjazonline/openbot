# 04 — Live models

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on 03A–03B. Measure real LLM judgment, prompt and charter edits, tool selection, and model
swaps inside cloned company setups, while every business side effect stays intercepted by
[01-eval-sandbox-companies/02](../01-eval-sandbox-companies/02-runtime-egress-and-worker-wall.md).
This is part of M1: it is the mode that answers whether a changed setup is better.

Disposable-integration acceptance against real external services, which this file's name still
mentions, is deferred (see [Boundary](#boundary-real-external-services)).

## Batch 04A — Delegated live inference inside attempt companies (M1)

Allow an authorized live-model run to execute real provider inference inside `eval_attempt`
companies without any credential entering a sandbox row:

- **Authority.** At run admission, and again before each dispatch, verify the actor's eval
  authority on the parent company and that the parent still has a usable model connection for
  every provider and model the cloned agents reference. A candidate that points an agent at a
  model the parent's connection does not list is refused at admission.
- **Resolution through the stub's recorded source.**
  - Inside the attempt company the normal lookup finds a keyless stub.
  - The **Eval Live Provider Delegate**, scoped to `(eval_run_id, attempt company)`, resolves the
    key in memory from the production connection that stub stands for
    (`sandbox_connection_stubs`), after rechecking that the connection still exists, still lists
    the model, and the run's grant is live.
  - The delegate resolves against the **source** company id. The credential resolver's refusal
    for sandbox company ids is never relaxed.
  - A unit created inside the sandbox that resolves to no stub fails closed
    (`sandbox.model_not_configured`); there is no fallback to another unit's or another company's
    connection.
  - No credential bytes are written to any sandbox table, snapshot, trace, or prompt.
- **Usage belongs to the parent.** Live eval spend is real spend on the parent's key. Settle
  actual usage to the parent company's usage records, attributed to the eval run, so it survives
  attempt teardown and appears in the parent's usage. Excluding sandbox companies from production
  rollups must not hide it.
- **Business effects stay intercepted.** While inference reaches the provider, everything else
  in the attempt company stays behind the wall:
  - outbound email and replies → `sandbox_intercepted_effects`;
  - HTTP/MCP/integration/local-agent tools → case fixtures, failing closed when unexpected;
  - cross-desk calls, room turns, and child workflows → the same attempt company and mode;
  - knowledge and memory → the frozen snapshot and case fixtures only;
  - human approvals → scripted stand-in decisions only.
- A model output, tool result, or procedure cannot switch modes, leave the attempt company,
  select another company's connection, or call an arbitrary URL.

**Focused checks:** `eval_live_boundary_`, `eval_live_delegate_`, and `eval_live_tools_` with
local scripted model HTTP servers and counted fake SMTP/HTTP/MCP/memory servers: nested workflows,
desk calls, room turns, direct agent tools, and unexpected operations cannot reach production
endpoints; the delegate refuses after the parent connection is removed or the model delisted; a
sandbox-created unit with no stub fails closed; usage lands on the parent and survives teardown;
and outgoing provider requests contain no expected answers, rubrics, credentials, or
foreign-company context.

## Batch 04B — Pre-call budgets and honest recovery (M1)

Enforce hard financial and operational caps on every live-model run:

- Require an explicit user-supplied run budget ceiling before paid dispatch; model grading
  ([05B](05-graders-trace-checks-and-hard-gates.md)) shares it.
- **Pre-call reservation.** Before every provider request (across concurrent attempts,
  multi-turn room and agent loops, retries, and judges), reserve bounded worst-case input/output
  capacity and settle actual usage afterward. Use the existing reservation paths (workflow budget
  and model usage); do not add a second ledger. Post-call token counters alone are not a guard.
- Enforce per-attempt and per-run wall deadlines, provider timeouts, maximum tool and room
  rounds, prompt/output byte limits, and per-source and global live-eval concurrency caps.
- Record the actual model ID and settings, the provider request ID when returned, actual usage,
  timing, and attempt outcome. An interrupted or dropped provider response stays
  `uncertain`/`error`; never silently reissue a possibly charged call. Any permitted retry
  consumes attempt and spend budget visibly.
- Cancellation, parent-connection revocation, or lease loss interrupts in-flight provider
  requests and prevents stale settlement.

**Focused checks:** `eval_live_budget_` and `eval_live_recovery_` database-backed concurrency
tests racing two workers for the final budget slice, duplicate worker dispatch, mid-run
connection revocation, dropped responses, provider 5xx/429 errors, cancellation, and lease loss.
Assert exact counted provider calls, usage accounting on the parent, and explicit
`uncertain`/incomplete outcomes.

## Boundary: real external services

Simulation inside sandboxes shows wiring and model behavior under fixtures. It does **not** show
real SMTP, OAuth, HTTP, or MCP server behavior, and no eval request can switch to production
credentials or dispatch a real write. Verifying real external effects needs disposable test
companies, accounts, and services in an operator/CI environment; that work, and any record of its
results, is deferred to a later plan ([README](README.md#deferred-to-a-later-plan)). Until then no
eval report claims external-service correctness.

## Exit criteria

Authorized live-model evals measure real LLM decisions across cloned company setups under pre-call
budgets, with the key resolved only through the parent's own connection, usage charged to the
parent, and no path to a production business effect.
