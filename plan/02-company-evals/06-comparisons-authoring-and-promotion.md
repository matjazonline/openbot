# 06 — Comparisons, authoring, and promotion

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on 04–05. Give company teams a clear, honest **Baseline versus Candidate** analysis across
cloned company setups, show the exact Blueprint diff beside behavioral regressions and fixes, and
hand approved changes to the existing explicit Blueprint preview/apply flow.

## Batch 06A — Matched comparisons, setup diffs, and evidence (M1)

Pair results strictly by `(case_id, suite_revision_id, repeat_idx)` across **Baseline** (a fresh
unmodified clone of current production) and **Candidate** (a modified `eval_sandbox` clone):

- **Complete comparison identity:** pin and display both subjects' `setup_snapshot_digest`,
  `base_blueprint_digest`, stub and stand-in tables, knowledge snapshot digest, execution mode,
  and grader identity.
- **Say what a subject is.** The baseline is labeled "clone of production", never "production",
  with its omission count and the units or desks marked unfaithful; cases that target one are
  flagged.
- **Say what the mode shows.** A scripted report carries the statement that prompt, model,
  charter, and skill-text changes have no effect in this mode, and lists `script_mismatch`
  attempts as not comparable. If the Blueprint diff contains only such changes, a scripted
  comparison is refused with that reason instead of producing an empty "no difference" result.
- **Exact Blueprint diff in the report:** show the structural Blueprint delta between baseline
  and candidate beside the results, so reviewers see which setup changes produced the observed
  differences. Because clone-only setup is read-only in a sandbox, this diff is the whole
  difference between the two subjects.
- Refuse unlabeled comparisons when suite revision, fixture environment, execution mode, or
  grader identity differ. Flag when live production has drifted since `base_blueprint_digest`.
- **Truthful metrics and slice visibility:**
  - Report expected, completed, failed, cancelled, expired, unavailable, and `script_mismatch`
    attempt counts prominently in the denominator.
  - Highlight per-case flips (regressions, fixes, high-variance repeats), hard-gate violations,
    routing/escalation/desk-call diffs, per-class confusion changes, quality by criterion, and
    separate subject and judge usage, labeled cost (with price basis or `unknown`), and latency
    with sample counts.
  - Surface candidate losses and critical slices; never let a global mean hide a broken
    department or desk route, a rare-class failure, or a missing attempt. Show counts, not
    confidence intervals, on small suites.
- **Suite thresholds and non-activating evidence:**
  - Thresholds are explicit reviewed suite policy. A passing verdict requires zero hard-gate
    failures, all mandatory checks and attempts present, and declared quality criteria met.
  - A report is auditable evidence for a release decision. Completing or passing an eval
    **never** mutates production, applies a Blueprint, publishes a workflow, or moves a binding.

**Focused checks:** `eval_comparison_` and `eval_release_evidence_` tests for matched identity,
incompatible suite/grader/mode rejection, the baseline and mode labels, refusal of a scripted
comparison over a prompt-only diff, Blueprint-diff rendering, partial attempts, repeated runs,
hard-gate regressions, rare-class loss, unknown/synthetic cost labeling, and proof that report
completion produces zero production mutations.

## Batch 06B — Company Evals UI and Blueprint promotion handoff (run admission in M1, the rest in M3)

Extend the company/department workspace with an integrated **Evals** area (no separate app,
following existing HTMX/CSRF/escaping/SSE/accessibility/Tailwind patterns, and rebuilding
`assets/app.css` for any new classes):

1. **The loop in the UI:**
   - **Sandboxes** (from [01-eval-sandbox-companies/04](../01-eval-sandbox-companies/04-editing-promotion-and-teardown.md)):
     clone production, open a sandbox to modify setup, inspect the diff.
   - **Suites and cases:** view and edit draft cases, review and freeze immutable revisions, and
     capture redacted cases from production runs, threads, or rooms.
   - **Run admission (M1):** choose suite revision, baseline (fresh production clone or a saved
     sandbox), optional candidate sandbox, execution mode (`Live model` with an explicit budget
     and provider egress confirmation, or `Scripted` for wiring checks), and repeat count. The
     form states what the chosen mode can show for the selected candidate's diff. Idempotency
     keys prevent duplicate paid submissions on double-click or reload.
   - **Progress and results:** SSE progress and cancellation, paginated per-case results, a trace
     inspector (department/desk/room/procedure timeline, intercepted emails and tool calls,
     expected versus observed facts, hard-gate status, incomplete and unavailable markers), and a
     side-by-side baseline/candidate view.
   - **Promote:** from a passing comparison, a **"Preview Blueprint promotion"** action opens the
     existing production Blueprint preview for the candidate's mapped export. It requires
     explicit human review and current production apply authority, refuses when production has
     drifted without the reviewer acknowledging it, and after apply links the fidelity check of
     [01-eval-sandbox-companies/04B](../01-eval-sandbox-companies/04-editing-promotion-and-teardown.md)
     from the report.
2. **Boundary and privacy hygiene:**
   - Ordinary single-workflow sample forms keep their current offline behavior.
   - Sensitive trace and case payloads stay behind company and access-ceiling authorization;
     never put case inputs, expected answers, or traces into URLs, operational logs, or
     notifications.
   - Editing a sandbox or suite draft while a run is executing never relabels the running or
     completed report; it stays tied to its frozen digests.

**Focused checks:** `eval_authoring_` HTTP/authorization/CSRF tests and a browser protocol fixture
covering suite revision authoring, clone → edit → run → compare → Blueprint preview handoff,
duplicate-submit idempotency, stale revision handling, SSE progress and cancellation, pagination,
HTML escaping, keyboard and error states, and restricted-reader blocking. Run affected existing
department/blueprint/workflow authoring and SSE tests.

## Exit criteria

Company teams can clone their setup, modify its promotable part, run budgeted live or scripted
evals against baseline and candidate snapshots, read reports that state what each subject and
mode can show, and promote approved changes through Blueprint preview/apply with confirmation
that production matches what was tested.
