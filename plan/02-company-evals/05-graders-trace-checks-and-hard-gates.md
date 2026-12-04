# 05 — Graders, trace checks, and hard gates

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on 03; the model judge uses 04. Grade company-wide attempt traces with a small,
code-owned library of deterministic checkers (M1) and an optional tool-less model judge (M3),
keeping non-negotiable hard-gate failures separate from subjective quality scores. Never allow
user-uploaded executable grader code.

## Batch 05A — Deterministic company/trace checkers and hard gates (M1)

Implement bounded, declarative deterministic checks over the normalized Attempt Trace (no Python,
shell, or JavaScript execution in assertions):

- **Organizational routing and coordination:** expected handling department, desk, agent, or
  procedure; expected or forbidden cross-desk `channel.call` edges; room turn participation and
  completion; escalation target and trigger condition.
- **Intercepted effects and communications:** allowed or forbidden outbound email recipients,
  subjects, bounded body/schema assertions, and exact or bounded send counts; allowed or
  forbidden HTTP/MCP/tool names, validated argument JSON-path predicates, and call counts.
- **Approvals, refusals, and workflow outputs:** required human approval checkpoint before an
  action, correct continuation or refusal after a stand-in decision, terminal run/thread status,
  and structured output schema/field checks.
- **Access and scope boundaries:** zero access-level or scope policy violations, zero forbidden
  cross-department or confidential-token leakage in outbound replies or tool arguments, and zero
  egress-wall violation attempts.

| Scenario family | Primary deterministic checks | Subjective quality judgment (optional, M3) |
| --- | --- | --- |
| Triage / routing | Handled by expected desk/department/agent, escalation/fallback, per-class confusion counts | Ambiguity handling and escalation clarity |
| Cross-desk and room collaboration | Expected desk calls/room turns, bounded rounds, no duplicate loops | Synthesis quality and handoff usefulness |
| Extraction and structured workflows | Output JSON schema, field values, null/absent handling | Faithfulness to source documents |
| Support / research | Required supported facts/citations, forbidden claims, abstention on missing context | Correctness, completeness, tone/clarity |
| External action | Authorized intent/destination, validated args, required approval, exact intercepted counts | Whether the proposed action satisfies the request |
| Document creation | Required content, factual assertions, intended workspace/export target | Readability and visual review (rendered artifact required for layout claims) |
| Human review and escalation | Escalation fired, reviewer context completeness, refusal/continuation behavior | Adequacy of the decision handoff |

Rules for deterministic checks and hard gates:

- Return explicit `missing_evidence` when required trace data is absent or truncated; avoid
  byte-for-byte assertions on natural language or exact internal step counts when several valid
  paths exist.
- Label simulated effect counts `intercepted`, never `delivered`.
- **Non-overridable hard gates:** any observed permission/scope violation, unauthorized
  disclosure, missing required approval, forbidden or duplicate external effect, or egress breach
  attempt fails the attempt and the run regardless of quality averages. Any `error` or `ungraded`
  mandatory check produces `fail` or `incomplete`, never `pass`.
- **Attempts that did not run to a gradable end are not graded as the subject's failure.** An
  `expired`, `cancelled`, `unavailable`, or `script_mismatch` attempt is `ungraded` and makes the
  aggregate `incomplete`. Hard gates already observed in its partial trace still count.
- A check that depends on time passing cannot be written; validation refuses it.
- Graders measure outcomes on the executed suite; a passing grade is never a runtime
  authorization control.

**Focused checks:** `eval_assertion_`, `eval_hard_gate_`, and `eval_metrics_` tests covering every
checker type, missing or truncated evidence, invalid paths/schemas, rare-class routing failures,
intercepted labeling, ungraded handling of expired and `script_mismatch` attempts, and high
quality scores failing when any hard gate triggers.

## Batch 05B — Tool-less model judge (M3)

Add optional LLM rubric grading for subjective criteria. Keep it small:

- Invoke an explicitly authorized parent-company judge model through the same delegate and budget
  as [04](04-live-models-and-disposable-integrations.md), with **zero tools**, strict structured
  JSON output, bounded trace/evidence input, and frozen rubric and reference definitions.
- Prepare judge inputs separately from subject execution. Frame subject outputs, traces, and
  reference snippets as untrusted data; never pass credentials to the judge or treat judge text
  as executable policy. A subject cannot choose its judge or edit thresholds.
- Use specific binary pass/fail rubric criteria, judged per attempt. Record criterion verdicts,
  short evidence pointers, and the judge model and settings; do not require or store hidden
  reasoning.
- Malformed output, provider error, or insufficient context yields `error`/`ungraded`, never a
  silent pass.
- **Provider egress consent and shared budget:** every judge call checks company model access,
  explicit provider egress consent (approving provider A to run agents does not approve sending
  company traces to provider B for grading), the access-level ceiling, and the shared run budget
  before dispatch. Report judge usage and latency separately from subject usage.
- The grading identity (judge model, rubric, thresholds) is frozen per run and changes whenever
  any of them changes. A judge verdict is labeled as uncalibrated model opinion; human
  calibration and blinded pairwise comparison are deferred.

**Focused checks:** `eval_judge_` and `eval_grader_security_` using local scripted judge fixtures
for valid and invalid structured outputs, prompt-injection attempts inside agent replies, missing
context, budget exhaustion, and refusal without egress consent.

## Exit criteria

Every verdict traces back to concrete company-level evidence and a frozen grader identity; hard
violations can never be averaged away; attempts that did not finish are never scored against the
subject; and the model judge is tool-less, budgeted, egress-consented, and labeled for what it is.
