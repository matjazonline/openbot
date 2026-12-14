# 02 — Capturing feedback when it happens

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [feedback-learning](README.md). Depends on [01](01-learning-records-and-prompt-layers.md)
for modes and scopes.

## Outcome

Every useful piece of feedback on a desk with learning on becomes a **signal** row, written in the
same transaction as the feedback itself and with no model call. There are four sources:

- a decision's written feedback;
- the reviewer's explicit **teach** mark;
- an agent's `propose_learning` suggestion;
- a run failure.

Signals record who wrote them, the access level of what they came from, and whether that run
answered an outside correspondent. Nothing is analysed or applied yet.

## Batch A — Signal store and the outsider predicate

1. **`learning_signals` table:**
   - `company_id`, `id`;
   - `department_id`: the desk's department when captured;
   - `channel_id`, `run_id`;
   - `workflow_id` and `step_key` when the signal names a step;
   - `kind`: `decision_feedback`, `teach`, `suggestion` or `run_failure`;
   - `decision_id`;
   - `text`: up to 4096 bytes;
   - `scope_hint`: `desk`, `department` or `step`;
   - `expected_label`, for classifier and decision corrections;
   - `author`: creation provenance, a member or an agent;
   - `external boolean`;
   - `access_level smallint`;
   - `state`: `pending`, `claimed`, `handled` or `dropped`;
   - `pass_run_id`, `deferrals`, `created_at`, `handled_at`.

   The foreign key to the run cascades, so a deleted run takes its signals with it.
2. **One outsider predicate.** Extract the query in `answers_external_on`
   (`src/adapters/persistence/workflow/channel_call_target.rs:716`) into a shared persistence
   function: does any message in the run tree's trigger, thread or source fall outside
   `internal_only`? Use it in both places. A signal's `external` is that predicate for its source
   run, evaluated at capture.
3. **Access level.** A signal's `access_level` is the source run's `content_level` at capture. For
   decision feedback, also take the level the decision page showed.
4. **Capture conditions.** A signal is written only when:
   - the source run is on a desk (not a room, not deskless);
   - the desk's effective mode is not `off`.
5. **Pending cap per department:** 500 signals. Above it, capture skips the signal and increments
   `departments.learning_signals_dropped`, shown on the Learning section and reset by the next pass.
   That count is the visible failure when the cap is approached.
6. **Retention.** Handled and dropped signals are deleted after 90 days, by the existing storage
   maintenance path. Pending signals deferred twice are dropped (see 03).

## Batch B — Decision feedback and the teach mark

1. **`SubmitDecision`** (`src/application/workflow/decisions.rs:56`) gets `teach: Option<TeachMark>`:
   - `scope`: `desk`, `department` or `step`;
   - `step_key`: required for `step`; it must be a model step of the run's pinned workflow version;
   - `expected_label`: only for an `ai.classify` or `decision.agent` step, and it must be one of
     that step's labels or choices;
   - `note`: up to 1024 bytes.

   The teach mark is part of `fingerprint()`, so a replay with a different mark is a conflict.
2. **Capture** in `submit_decision` (`src/adapters/persistence/workflow/decisions.rs:32`), in the
   transaction that applies the submission and only on first application, never on replay:
   - feedback with no teach mark writes a `decision_feedback` signal;
   - a teach mark writes a `teach` signal carrying the mark and the feedback text.

   The decision row keeps its current meaning.
3. **Reply approvals.** Desk reply approvals park on decisions (`channel_reply_proposals.approval_decision_id`).
   Confirm they are submitted through the same command. If any path writes submissions elsewhere,
   capture there too, in its own transaction.
4. **Decision page** (`src/adapters/http/pages/workflow_decision/forms.rs`). A "Teach this desk"
   fieldset appears only when the desk's effective mode is not `off`:
   - a checkbox;
   - a scope choice (this desk, its department, one step);
   - a step select listing the run's model steps;
   - for a classifier or `decision.agent` step, a select of its labels;
   - an optional note.

   Label it for screen readers and keep the existing submit flow.

## Batch C — Agent suggestions: `propose_learning`

1. **`AgentBuiltinTool::ProposeLearning`** (`propose_learning`) in
   `src/domain/entities/agent_capability.rs:77`, with effect `Write`.
   - Input: `{text: 1–512 bytes, scope: desk|department|step, reason: 1–500 chars}`.
   - Output: `{status: "queued", signal: uuid}`.
   - Description: "Suggest a lasting practice when a company member corrects you or says how work
     should be done from now on. A person or the company's policy decides; this never changes your
     current instructions."
2. **Offered** only to an `agent.run` on a desk whose effective mode is not `off`, as the memory
   tools are offered only while memory is on. A call after the mode turned off is refused with
   `learning.not_enabled`. It is granted per agent like other built-ins. Include it in the library
   agents that answer desks (`src/application/use_cases/builtin_agent_library.rs`) and in the
   authoring picker.
3. **Limits:** at most 3 suggestions per run (`learning.suggestion_limit`), and the same text twice
   in one run is queued once. Replays return the original result keyed by the invocation, following
   the memory tool's checkpoint pattern (`src/adapters/persistence/workflow/memory_tool_checkpoint.rs`).
4. The signal's author is the agent. `external` and `access_level` come from the run.

## Batch D — Run failures

1. In the transaction that settles a run as failed (`settle_run`,
   `src/adapters/persistence/workflow/recovery.rs:259`, and the guard and cancellation paths that
   set `failed`), write a `run_failure` signal for root runs on a desk with learning on.
   - It records the step key and failure code.
   - The last tool error is included only when it is at or below the signal's level.
2. This shares its insertion point with
   [agent-builder-debugging 04](../.archive/agent-builder-debugging/04-failure-note-in-thread.md). Whichever
   lands second integrates into the same transaction.

## Focused checks

Database tests use the prefix `learning_capture_`:

- capture on first application only, never on replay;
- a teach mark with an invalid step or label is refused;
- no signal when the mode is off, in a room, or on a deskless run;
- `external` is true on a public desk and on a members-only desk that received outside mail, and
  false on an internal-only thread;
- the level is recorded;
- the pending cap counts dropped signals;
- `propose_learning` is offered only when on, refused after turning off, limited to 3 per run, and
  idempotent on replay;
- a failed root run writes one signal and a failed child writes none;
- **competing settlement and cancellation of the same run write one signal between them.**

Also run the existing `workflow_decision`, `channel_call_target` and memory-tool replay tests, and
a browser protocol for the teach fieldset. Run `./scripts/check-css.sh`.

## Acceptance

- A reviewer's feedback, an agent's suggestion and a failure each leave exactly one signal, with
  author, level and outsider flag, in the transaction that produced them.
- No feedback path makes a model call or delays the business run beyond one insert.
