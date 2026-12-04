# 02 — Company evaluations (sandbox-clone evals)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed implementation, 2026-12-04; revised the same day after a review against the code.
This plan **replaces** the older single-workflow [evals](../evals/README.md) plan (which can be
removed once this replacement is accepted). Nothing in this plan is implemented, and this plan
makes no claim that any company setup, workflow, provider, or integration has passed the checks
described here.

**Prerequisite:** [01-eval-sandbox-companies](../01-eval-sandbox-companies/README.md) must land
first. It provides zero-egress sandbox companies (`eval_sandbox` and ephemeral `eval_attempt`),
the clone with its three setup classes, operators and stand-ins, frozen snapshots, the measured
cost of an attempt company, and Blueprint preview/apply promotion with a fidelity check.

### Core model: clone → modify → run scenarios → compare → promote

Each production company owns versioned **evaluation suites** that run against **cloned sandbox
snapshots** of that company's real organizational setup, through the real runtime:

1. **Clone** the production company into an `eval_sandbox`.
2. **Modify** the promotable setup of the candidate sandbox in the normal UI (an agent prompt or
   model, a department charter, a desk binding, a procedure, scopes, budgets).
3. **Run scenarios** from a suite against frozen snapshots of **Baseline** (a fresh clone of
   current production) and **Candidate** (the modified sandbox). Each attempt runs in an
   ephemeral `eval_attempt` company.
4. **Compare** company-wide traces and deterministic checks side by side with the exact
   **Blueprint diff** between baseline and candidate.
5. **Promote** (a separate authorized action): hand the candidate's Blueprint diff to the
   existing **Blueprint preview → apply** flow. An eval run can never mutate production.

Keep the existing single-workflow offline `sample` runner untouched. Do not build a second
organization/workflow engine, a provider SDK stack, an executable user-code grader plugin system,
or a hosted eval-service dependency.

## What each mode can and cannot show

This decides the build order, so it is stated first.

| Change in the candidate | Live model | Scripted |
| --- | --- | --- |
| Agent prompt, model, charter, skill text | Measured | **No effect.** Model outputs come from the case, so baseline and candidate behave the same |
| Routing rule, desk binding, scope, approval requirement, procedure branch | Measured | Measured, while the scripted turns still match the agents the scenario reaches. Otherwise the attempt ends `script_mismatch`, which means "not comparable", not "worse" |

- **Live model** runs real inference through an authorized delegated connection of the parent
  company under a pre-call budget. Every business effect stays intercepted. It answers the
  question most authors ask: is the changed setup better?
- **Scripted** runs the same runtime with model turns supplied by the case, at no cost and with
  no credentials. It is a wiring check and a regression guard for routing, scopes, approvals, and
  branching. A scripted pass is never reported as evidence about prompt or model quality.
- Neither mode proves real external-service behavior, and neither can test delay-based
  escalation, timeouts, or schedule cadence: sandboxes have no simulated clock. A baseline is a
  clone, not production; every report repeats the clone's omission count.

## Implementation order

Build a thin slice that answers the main question end to end, then widen.

| Milestone | Delivers | Batches |
| --- | --- | --- |
| **M1 — Live slice** | One trigger kind (`inbound_message`) with scripted human decisions and tool fixtures; live-model runs under a budget; deterministic checks and hard gates; a baseline/candidate report with the Blueprint diff | 01A–01B, 02A, 03A–03B, 04A–04B, 05A, 06A, and run admission from 06B |
| **M2 — Scripted mode and all entry points** | Scripted model turns for wiring checks; `desk_call`, `room_message`, `schedule_fire`, `workflow_start`, and `follow_up` triggers | 03C, the remaining triggers in 01A and 03A |
| **M3 — Authoring, judges, and promotion** | Case capture from real failures, the tool-less model judge, the full Evals UI, the promotion handoff, final verification | 02B, 05B, 06B, 07 |

M1 is tested against local scripted model servers, so it needs no provider credentials in CI.
Each milestone ends with its focused checks and the matching part of the two-company acceptance
in [07](07-verification-and-operations.md); the full CI gate runs once, at the end.

| Group | Deliverable | Depends on |
| --- | --- | --- |
| [01 — Contracts and scenario model](01-contracts-and-scenario-model.md) | Suites, immutable revisions, entry-point scenarios, frozen subjects, modes, caps, and honest verdicts | [01-eval-sandbox-companies](../01-eval-sandbox-companies/README.md) |
| [02 — Storage, suite management, and capture](02-storage-suite-management-and-capture.md) | Company-scoped immutable suite revisions, authorization, authoring, and redacted capture from real runs | 01 |
| [03 — Company runner and orchestration](03-scripted-company-runner-and-orchestration.md) | One attempt through the real runtime with a defined quiescence predicate and trace; durable bounded orchestration; scripted model turns | 02 |
| [04 — Live models](04-live-models-and-disposable-integrations.md) | Budgeted live inference inside attempt companies through the parent's delegated connections, with usage settled to the parent | 03A–03B |
| [05 — Graders, trace checks, and hard gates](05-graders-trace-checks-and-hard-gates.md) | Deterministic org/trace/effect/scope checks, non-overridable hard gates, and a tool-less model judge with egress consent | 03; 04 for the judge |
| [06 — Comparisons, authoring, and promotion](06-comparisons-authoring-and-promotion.md) | Matched baseline/candidate reports with Blueprint diffs, the Evals UI, and the promotion handoff | 04–05 |
| [07 — Verification and operations](07-verification-and-operations.md) | Two-company end-to-end proof, final full CI gate, retention, and operating guidance | All preceding groups |

## Isolation granularity

Each attempt gets its own `eval_attempt` company **if** the measurement in
[01-eval-sandbox-companies/03C](../01-eval-sandbox-companies/03-full-company-cloning-and-stubs.md)
shows p95 instantiate plus teardown at or below 2 s on the reference company. Otherwise one
company serves a (subject, repeat): its cases run one at a time in suite order, and a case that
declares it writes memory, room state, or budgets still gets its own company. Record the measured
numbers and the choice here before starting group 03:

> Granularity: _not yet measured._

## Decisions carried forward and adapted

- Start with about 20–30 reviewed cases per company or department area, then grow from observed
  failures. Small suites catch regressions; they are not statistical proof.
- A case separates **execution input** (entry events, fixtures, scripted tool/model/human
  responses) from **grading-only data** (reference facts, expected routing/effects, assertions,
  rubrics). Grading data never enters agent prompts, fixture outputs, or attempt company storage.
- Freeze the suite revision, grader identity, and setup snapshot digest for every run. Compare
  matched case/repeat pairs; expose missing, failed, cancelled, and `script_mismatch` attempts in
  the denominator.
- Permission/scope violations, unauthorized disclosure across access levels or departments,
  missing required approval, forbidden or duplicate effects, and any egress-wall violation are
  **hard failures**. Quality averages cannot override them.
- Prefer deterministic checks over traces, routing, state, and intercepted effects. A model judge
  is optional, tool-less, budgeted, and needs explicit provider egress consent.
- Suites, traces, grading prompts, and reports stay scoped to the parent production company and
  at least as restricted as all included source content.
- Eval execution can never promote a Blueprint, publish a workflow, activate an agent, move a
  binding, send a real reply, or mutate production memory.

## Deferred to a later plan

Left out on purpose so the first version stays small. None is needed for M1–M3.

- Development versus held-out case splits.
- Human calibration labels and judge-versus-human agreement metrics.
- Blinded pairwise judging with balanced presentation order.
- JSON/YAML suite import and export.
- Disposable-integration acceptance (real external services in an operator/CI environment) and
  its evidence records.
- Backup/restore semantics specific to eval data.
- Simulated time, and the memory service inside sandboxes.

## Existing owners and reference guidance

- [01-eval-sandbox-companies](../01-eval-sandbox-companies/README.md) owns sandbox company
  isolation, the wall, the clone and its classes, operators and stand-ins, frozen snapshots, the
  sandbox control operations, and promotion.
- [WorkflowEngine](../../src/infra/workflow.rs), [WorkflowAgentRuntime](../../src/application/workflow/),
  message admission, room turns, reply publication, and [DeliveryWorker](../../src/main.rs) own
  the real runtime that attempts execute.
- [Workflow budget reservation](../../src/adapters/persistence/workflow/budget.rs) and
  [model usage](../../src/adapters/persistence/model_usage/mod.rs) own pre-call reservation and
  usage accounting.
- [Sample contracts](../../src/application/workflow/sample/types.rs),
  [PreparedSample](../../src/application/workflow/sample/definitions.rs), and
  [workflow-sample-boundary.py](../../scripts/workflow-sample-boundary.py) remain untouched and
  offline for single-workflow editor samples.
- [Department Blueprints](../../src/application/blueprint/) and the
  [blueprint UI](../../src/adapters/http/pages/company_departments/blueprint.rs) own diff, preview,
  and apply.

Read applicable `AGENTS.md` files and run `trail ask` before exploring source. Record focused
commands, nonzero selected/executed counts, results, and unavailable checks per batch. Every
Markdown file here must appear in `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs`.
