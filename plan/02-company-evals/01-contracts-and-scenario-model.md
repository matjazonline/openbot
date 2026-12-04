# 01 — Contracts and scenario model

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on [01-eval-sandbox-companies](../01-eval-sandbox-companies/README.md). Define the domain
contracts for company-owned evaluation suites, entry-point scenarios, frozen subjects, execution
modes, hard caps, and honest verdicts, independent of HTTP, SQLx, browser, and provider SDK types.

## Batch 01A — Suites, entry-point scenarios, and frozen subjects

Use typed identities for a production-company-owned **suite**, immutable **suite revision**,
**case**, **eval run**, **subject** (baseline or candidate), and **attempt**:

- A suite belongs to one `production` company (optionally tagged with a department, desk, or
  workflow focus for organization). It has an editable draft plus immutable reviewed revisions.
- Changing any case, trigger, fixture, expected outcome, rubric, hard gate, or threshold creates
  a new immutable revision. Runs pin the exact revision ID and content digest, never a moving
  draft.
- **Entry triggers** mirror real application entry points and are delivered through the sandbox
  control operations of
  [01-eval-sandbox-companies/02A](../01-eval-sandbox-companies/02-runtime-egress-and-worker-wall.md),
  not a custom workflow language. Senders and deciders are stand-ins or external identities
  defined by the case; no trigger acts as a real user.
  - M1: `inbound_message` — a message or email addressed to a desk slug, a department or
    principal address, or a room, with sender identity, access context, subject, body, and
    bounded attachments.
  - M1: `human_decision` — a scripted approval, rejection, or reply for a stand-in, keyed to the
    awaited review or reply checkpoint.
  - M2: `desk_call` — a desk's intake (`channel.call`) with structured parameters and caller
    scope.
  - M2: `room_message` — a message or `@mention` posted into a cloned room as a stand-in.
  - M2: `schedule_fire` — fire a named cloned schedule now. It runs at the real current time;
    there is no simulated timestamp.
  - M2: `workflow_start` — a cloned workflow or procedure started directly with explicit inputs
    and department/desk context.
  - M2: `follow_up` — a later turn staged after an earlier trigger settles.
- **Not expressible:** anything that depends on time passing (delay-based escalation, timeouts,
  schedule cadence). Validation refuses a case that tries, with that reason.
- **Strict input versus grading-only separation:**
  - *Execution input* holds triggers, optional per-case fixture knowledge/memory, deterministic
    tool/HTTP/MCP/email fixtures, scripted human decisions, and (in scripted mode) scripted model
    turns.
  - *Grading data* holds reference facts, expected routing/escalation/approval constraints,
    allowed/forbidden effects, structured assertions, and rubrics.
  - Type-level and preparation-path invariants keep grading data out of attempt company state,
    model prompts, and fixture responses.
- **Frozen subjects.** Each compared subject pins an immutable frozen snapshot
  (`setup_snapshot_digest`, Blueprint digest, stub and stand-in tables, knowledge digest, the
  clone's omission count and unfaithful units/desks, and the source sandbox if any), captured
  once at run admission. Editing the `eval_sandbox` or production afterward never alters an
  admitted run.
- **Unfaithful targets.** A case whose trigger targets a desk or unit the clone marked unfaithful
  is flagged at run admission and in the report; it is not silently run as if faithful.
- **Deterministic fixture matching.** Fixtures match by stub name, operation, validated
  arguments, and logical call occurrence. Unexpected calls, exhausted fixtures, and ambiguous
  matches fail visibly; a fixture is never returned regardless of arguments.

**Focused checks:** `eval_contract_`, `eval_scenario_`, `eval_fixture_`, and `eval_subject_` unit
tests covering schema validation, stable content digests, trigger validation (including refusal
of time-dependent cases), deterministic fixture matching, and structural separation of grading
data from execution inputs.

## Batch 01B — Execution modes, verdicts, and enforced limits

Represent execution modes as explicit domain variants:

- `LiveModel` — requires an authorized delegated model connection from the parent production
  company and an explicit run budget cap. Business tools, email, HTTP/MCP, schedules, and memory
  stay intercepted.
- `Scripted` — requires scripted model turns (or an agent-less scenario) and no provider
  credential; labels all token usage `synthetic`.

There is no mode, flag, or record that lets a run reach real external services.

Distinguish three things and never collapse them:

- **Execution status:** `completed`, `failed`, `cancelled`, `expired`, `unavailable`,
  `script_mismatch`.
  - `script_mismatch` (scripted mode only): the runtime asked for a model turn the case did not
    script, or left scripted turns unused. It means the script no longer describes this setup. It
    is reported as *not comparable* and is never counted as a candidate regression or as a pass.
- **Grader status:** `passed`, `failed`, `error`, `ungraded`.
- **Aggregate verdict:** `pass`, `fail`, `incomplete`. A timed-out attempt, cancelled run,
  `script_mismatch`, ungraded mandatory check, or missing judge never becomes `pass`.

A report's claims are bounded by mode: a scripted run's verdict covers wiring checks only (see
[What each mode can and cannot show](README.md#what-each-mode-can-and-cannot-show)).

Record per-attempt structured evidence: case/repeat/subject identity, frozen snapshot digest,
company-wide trace summary (departments, desks, rooms, agents, procedures touched, escalations,
approvals), intercepted effects, actual or explicitly `synthetic` usage, price estimates only with
a recorded price basis (otherwise `unknown`), wall duration, diagnostics, and per-criterion
verdicts. Do not require or retain hidden model reasoning.

Initial code-owned caps (preserving any stricter platform/model/tool/sandbox caps):

- 100 cases/revision, 5 repeats/case, 2 compared subjects, 1,000 total case attempts/run
  including retries;
- 256 KiB per case definition, 8 MiB per suite payload, 2 MiB per case trace/report;
- concrete defaults, tested in the owning layer, for total stored run payload, queue depth,
  per-attempt wall deadline (for example 120 s), run wall deadline, and maximum judge calls;
- any user-supplied lower inference budget is enforced before dispatch and shared across subject
  turns, retries, and model grading;
- reports are paginated; limit refusals and truncations are explicit and never drop required
  grading evidence. Any raised bound needs an early-failure CI signal and a recorded reason.

**Focused checks:** `eval_bounds_` and `eval_verdict_` unit tests at and beyond every cap
(case × repeat × subject overflow, payload sizes, synthetic versus actual/unknown usage,
incomplete grading, `script_mismatch` never passing or counting as a regression, and hard-gate
override rules). Select tests with `-- --list` first and reject zero matches.

## Exit criteria

Domain contracts express entry-point company scenarios, immutable frozen subjects, strict
input/grading separation, two explicit modes with stated limits on what each can claim, enforced
caps, and truthful verdicts, without introducing a second workflow or organization engine.
