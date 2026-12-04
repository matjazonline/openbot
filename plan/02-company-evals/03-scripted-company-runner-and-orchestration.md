# 03 — Company runner and orchestration

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on 02. Execute a suite revision against frozen company setup snapshots by instantiating
`eval_attempt` companies and driving the **real production runtime** inside them, with
deterministic tool/channel fixtures and scripted human decisions. The runner is the same for both
modes; only the model provider differs (live in [04](04-live-models-and-disposable-integrations.md),
scripted in batch 03C below). Keep the existing single-workflow offline `sample` runner unchanged.

Before starting, record the isolation granularity in the [README](README.md#isolation-granularity)
from the measurement in
[01-eval-sandbox-companies/03C](../01-eval-sandbox-companies/03-full-company-cloning-and-stubs.md).
The steps below describe one company per attempt; under the fallback the same steps run per
(subject, repeat) with cases one at a time, and a case's trace is the causal tree of the work its
own triggers started.

## Batch 03A — One attempt through the real runtime (M1; remaining triggers in M2)

For each `(case, repeat, subject)` attempt:

1. **Instantiate.** Create an `eval_attempt` company from the subject's frozen snapshot. Apply the
   case's fixture knowledge/memory inside that company only. Grading data never enters it.
2. **Bind fixtures and decisions.**
   - Attach the case's validated HTTP/MCP/tool fixtures to `SandboxEffectDispatcher`
     ([01-eval-sandbox-companies/02](../01-eval-sandbox-companies/02-runtime-egress-and-worker-wall.md)).
   - Hold the case's scripted stand-in decisions for delivery when the matching review, approval,
     or reply is awaited. A decision the runtime never asks for, and a request the case did not
     script, are both recorded as evidence.
3. **Drive entry points.** Deliver the case's triggers through the sandbox control operations,
   which use the real admission paths scoped to the attempt company.
4. **Settle on a defined quiescence predicate.** "Wait until it is done" is one SQL predicate,
   owned beside the queue tables, that is true when the company has no claimable or in-flight
   work:
   - It covers every company-scoped table that holds pending work, at least workflow jobs and
     executions, `workflow_message_intents`, `room_turns`, `channel_reply_decisions`,
     `inbound_events`, `message_deliveries`, `notification_events`, `schedule_runs`,
     `workflow_jev_invocations`, and `background_tasks`.
   - A test enumerates company-scoped tables with lease or claim columns from the catalog and
     fails when one is neither covered by the predicate nor explicitly exempted with a reason, so
     a queue added later cannot be silently missed.
   - If a handoff between two workers exists only in memory between commits, make it durable or
     cover its source row; record what was found.
   - The driver loop is: deliver a trigger → wait for quiescence → deliver the next scripted
     decision or follow-up, if one is awaited → repeat → collect. Waiting on a stand-in with no
     scripted decision left is quiescent and is recorded as "waiting on a human".
   - The per-attempt wall deadline ends the wait with status `expired`. Steps slow down when the
     shared worker fleet is loaded, so an expired attempt is reported as incomplete, never as a
     failure of the subject.
5. **Extract the trace, persist, and tear down.**
   - Collect a bounded, normalized **Attempt Trace** from the attempt company: departments,
     desks, rooms, agents, and procedures activated; routing and escalation path; the cross-desk
     `channel.call` tree; room turns; human approval/review requests and decisions; intercepted
     emails and HTTP/MCP/tool calls (`sandbox_intercepted_effects`); access-scope and denial
     events; terminal statuses; usage; and wall timing.
   - Persist the trace and deterministic verdicts atomically under the parent company's eval
     tables, then tear the attempt company down (with the TTL reaper as the crash-safe fallback).
   - Recheck authority and the access ceiling whenever a stored trace or report is read.

**Focused checks:** `eval_runner_inbound_`, `eval_runner_decisions_`, `eval_runner_quiescence_`,
and `eval_runner_isolation_` database-backed tests (M1) exercising inbound messages, human
approvals, intercepted emails/HTTP/MCP calls, unexpected and exhausted fixtures, the quiescence
predicate under real workers (including the catalog-coverage test), an attempt that expires, and
parallel attempts proving no state crosses between them. In M2 add `eval_runner_rooms_`,
`eval_runner_desk_call_`, `eval_runner_schedule_`, and `eval_runner_procedures_`. Run
`scripts/workflow-sample-boundary.py` and existing `workflow_sample_` tests to prove ordinary
workflow samples remain untouched.

## Batch 03B — Durable bounded orchestration and fairness (M1)

Reuse the repository's existing bounded job/lease/fencing infrastructure; do not build a separate
scheduler:

- Persist immutable run admission manifests and logical `(run_id, subject_id, case_id,
  repeat_idx)` attempt rows.
- Claim attempts with lease fencing and revision checks, bounded retries and backoff, and current
  parent-company authority. Settle attempt evidence and trigger teardown atomically.
- **Cancellation and lease loss:** cancel in-flight work inside the attempt company, wait for it
  to stop, prevent late results from overwriting newer attempts or completing a cancelled or
  expired run, and schedule teardown.
- Resume only missing eligible attempts; show repeated and retried attempts instead of hiding
  flaky failures behind silent retries.
- **Capacity:** concurrent attempts are bounded by the per-source `eval_attempt` quota and by the
  per-source sandbox capacity limit of
  [01-eval-sandbox-companies/02B](../01-eval-sandbox-companies/02-runtime-egress-and-worker-wall.md).
  Enforce queue admission limits, per-attempt and per-run wall deadlines, bounded shutdown drain,
  and terminal states for exhausted or poison jobs. A failing batch never hot-spins or starves
  production companies or other tenants.
- Small suites use this same durable path, never an untracked task behind an HTTP handler.

**Focused checks:** `eval_jobs_`, `eval_cancellation_`, and `eval_fairness_` with isolated real
PostgreSQL (`own_database`): two competing workers, crash/restart mid-attempt (asserting orphan
`eval_attempt` cleanup), lease loss, cancellation racing settlement, poison batches, retry
exhaustion, and a production company making uninterrupted progress during a saturated eval run.

## Batch 03C — Scripted model turns for wiring checks (M2)

Add scripted mode on the same runner:

- Attach a case's scripted model turns to the attempt company's **scripted sandbox provider**,
  matched by target agent, step, and turn index. No network, usage labeled `synthetic`.
- A requested turn the case did not script, or scripted turns left unused, ends the attempt
  `script_mismatch` ([01B](01-contracts-and-scenario-model.md)); it is never served the next
  queued turn regardless of who asked.
- **Record, do not hand-write.** Writing model turns for a multi-agent scenario by hand is slow
  and brittle. An author may save the model turns of a reviewed live attempt as a case's scripted
  turns, at the access level of that attempt. Hand editing stays possible.
- Scripted comparisons are limited to wiring: a scripted report states that prompt, model,
  charter, and skill-text changes have no effect in this mode, and lists `script_mismatch`
  attempts as not comparable.

**Focused checks:** `eval_scripted_provider_`, `eval_scripted_mismatch_`, and
`eval_scripted_record_` tests: deterministic matching, mismatch on an unscripted and on an unused
turn, a candidate routing change producing `script_mismatch` rather than a regression, recording
turns from a live attempt and replaying them to the same trace, and zero provider calls.

## Exit criteria

A suite revision runs against frozen cloned company snapshots through the real organization
runtime with a tested definition of "settled", isolated attempts, durable trace capture, prompt
teardown, bounded capacity, and no impact on production companies or existing workflow samples;
scripted mode adds a free wiring check that never overstates what it shows.
