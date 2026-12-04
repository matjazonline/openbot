# 07 — Verification and operations

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on [01-eval-sandbox-companies](../01-eval-sandbox-companies/README.md) and groups 01–06 of
this plan. Prove end to end that company-clone evaluations are reproducible, tenant-safe,
zero-egress, budgeted, and operationally bounded across real organizational workflows. Publishing
this plan is not evidence that any check has passed.

## Batch 07A — Focused checks and integrated two-company acceptance

Record exact commands, revision, environment, nonzero selected/executed counts (`-- --list` before
running, rejecting zero matches), results, and unavailable checks per batch:

| Group | New focused test families | Additional proof |
| --- | --- | --- |
| 01 | `eval_contract_`, `eval_scenario_`, `eval_fixture_`, `eval_subject_`, `eval_bounds_`, `eval_verdict_` | Stable digests, triggers, refusal of time-dependent cases, answer separation, all caps, `script_mismatch` rules |
| 02 | `eval_storage_`, `eval_authorization_`, `eval_admission_`, `eval_dataset_` | Composite tenant FKs, access ceiling, demoted admin, competing writers, redacted capture |
| 03 | `eval_runner_inbound_`, `eval_runner_decisions_`, `eval_runner_quiescence_`, `eval_runner_isolation_`, `eval_runner_rooms_`, `eval_runner_desk_call_`, `eval_runner_schedule_`, `eval_runner_procedures_`, `eval_jobs_`, `eval_cancellation_`, `eval_fairness_`, `eval_scripted_provider_`, `eval_scripted_mismatch_`, `eval_scripted_record_` | Real runtime inside `eval_attempt`, quiescence catalog coverage, no cross-attempt leaks, worker races, record/replay, sample boundary intact |
| 04 | `eval_live_boundary_`, `eval_live_delegate_`, `eval_live_tools_`, `eval_live_budget_`, `eval_live_recovery_` | Counted local model/SMTP/HTTP/MCP servers, delegate through the stub's source, usage on the parent, budget contention, revocation |
| 05 | `eval_assertion_`, `eval_hard_gate_`, `eval_metrics_`, `eval_judge_`, `eval_grader_security_` | Every trace checker, non-overridable hard gates, ungraded unfinished attempts, prompt-injection boundary |
| 06 | `eval_comparison_`, `eval_release_evidence_`, `eval_authoring_` | Blueprint diff beside behavioral diff, subject and mode labels, browser protocol fixture, no silent production apply |
| 07 | `eval_e2e_`, `eval_retention_` | Two-company acceptance, teardown/retention, full CI gate |

Use `own_database` for global or unscoped worker claims, cleanup sweeps, and whole-table
assertions. Apply the init schema to a fresh disposable PostgreSQL database and regenerate and
check `.sqlx` for changed SQL. Missing database, browser, or provider credentials are reported as
unavailable coverage, never silently skipped as a passing check.

Two-company integrated acceptance (`eval_e2e_`), grown by milestone:

- **Setup:** two production companies (A and B) with encrypted credentials, multi-department
  trees, desks, rooms, schedules, skill files, procedures (with HTTP/MCP/workflow tools), and
  multi-level knowledge documents.
- **M1:** clone company A → modify an agent prompt and a desk binding → run matched baseline and
  candidate suites in live mode against local scripted model servers, with repeats, over
  inbound-message scenarios with human approval and an external action.
  Prove: answer/rubric isolation; no cross-attempt contamination; zero hits on counted production
  sinks; tenant and access-level containment against company B and against a demoted or
  low-access admin of A; non-overridable hard gates; honest partial, expired, and cancelled
  reports; usage recorded on company A; and crash/lease-loss recovery leaving no `eval_attempt`
  company behind.
- **M2:** add cross-desk `channel.call`, room collaboration, an explicit schedule fire, a direct
  workflow start, and a follow-up. Record a live attempt's turns, replay them in scripted mode to
  the same trace, and show a routing change producing `script_mismatch`, not a regression.
- **M3:** capture a redacted case from a failed production run, grade with a local scripted
  judge, open the Blueprint promotion preview from a passing comparison, apply it, and confirm
  the fidelity check reports that production matches the candidate. No step applies anything
  automatically.

## Batch 07B — Final full-suite gate

Run once after complete integration, reconciled against current [CI](../../.github/workflows/ci.yml)
with locked dependencies, SQLx CLI, Chromium, and isolated PostgreSQL (query-statistics enabled,
parameter logging disabled):

```sh
cargo fmt --all -- --check
git diff --check
cargo check --locked --offline --all-targets
cargo clippy --locked --offline --all-targets -- -D warnings
SQLX_OFFLINE=false cargo sqlx migrate run
SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets
cargo test --locked --offline --all-targets --no-run
scripts/test-network-isolation.sh cargo test --locked --offline --all-targets
scripts/test-network-isolation.sh scripts/stack-budget.sh --offline
scripts/test-network-isolation.sh scripts/lease-budget.sh --offline
npm run check:css
npm run test:run-counts
node --test scripts/tests/sse-navigation.mjs scripts/tests/agent-runtime.mjs scripts/tests/workflow-runs.mjs scripts/tests/workflow-conversations.mjs scripts/tests/workflow-samples.mjs
scripts/tests/deploy.sh
scripts/tests/credential-key-rotation.sh
scripts/tests/transport-boundary.sh
scripts/transport-boundary-check.sh
python3 scripts/tests/workflow-sample-boundary.py
python3 scripts/workflow-sample-boundary.py
python3 scripts/tests/knowledge-model-prepare.py
python3 scripts/check-integration-docs.py
```

Also run all existing CI browser/memory/image gates plus the sandbox outbound-path boundary
script with its self-test and the sandbox and eval authoring browser fixtures. Pin any new git
dependencies and preserve non-root production execution, offline compilation, and stack/lease
budget checks.

Run **real-provider acceptance** separately, outside network-isolated CI, with an explicitly
authorized test budget and a disposable test company: execute one live-model comparison and one
model-judge grading, verify actual usage, pricing, and error behavior, and record any unavailable
credentials or provider limits.

## Batch 07C — Retention, operations, and release

- **Bounded retention and teardown:** reuse the existing cleanup/maintenance owner for bounded
  deletion of expired bulky traces, grading prompts/evidence, and orphaned `eval_attempt` or
  expired `eval_sandbox` companies. Define concrete retention defaults (for example 30 days for
  bulky traces; explicit delete for compact run summaries, verdicts, and immutable suite
  revisions). Prevent cleanup/cancellation races from reviving expired evidence or leaving orphan
  sandbox storage.
- **Never replay paid work.** A restart, a restored database, or a resumed run never re-dispatches
  a live-model attempt that may already have been charged.
- **Privacy-safe operational logging:** emit company/run/attempt IDs, progress counts, typed
  error codes, and aggregate usage/latency. Never log case inputs, expected answers, judge
  prompts, intercepted payloads, or secrets.
- **Accurate operator documentation:** document who may use evals, sandbox cloning and its
  omissions, what live and scripted modes each show, redacted case capture, provider egress
  consent and pre-call budgets, Blueprint promotion and the fidelity check, and retention. State
  plainly what evals cannot test: real external services, delay-based escalation, timeouts,
  schedule cadence, and production memory. Name only configuration keys the application actually
  reads, and never claim exact LLM reproducibility, statistical certainty, or runtime security
  from an eval score.
- **Release criteria:** zero unresolved cross-company leaks, production side-effect escapes,
  answer/rubric leaks, budget over-dispatches, stale-owner settlements, orphan sandbox leaks, or
  false passing verdicts. Once this replacement plan is accepted, remove the superseded
  `plan/evals/` directory and its entries in `NO_BACKWARD_COMPATIBILITY_NOTES`, keeping every
  Markdown file in `plan/01-eval-sandbox-companies/` and `plan/02-company-evals/` registered in
  `src/main.rs`. Refresh trail/graft after substantial implementation.

## Exit criteria

Company-clone evaluations deliver reproducible, tenant-safe, zero-egress evidence across whole
company setups with truthful comparisons, safe Blueprint promotion, bounded operations, and a
complete passing CI gate.
