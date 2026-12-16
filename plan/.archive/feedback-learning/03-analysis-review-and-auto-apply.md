# 03 — Analysis pass, review and auto-apply

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [feedback-learning](README.md). Depends on [02](02-capturing-feedback.md).

## Outcome

Each department with learning on runs a scheduled **pass**: an ordinary workflow on the
department's own desk. A pass:

1. claims the department's pending signals;
2. asks a model for proposed changes;
3. applies what auto mode allows;
4. sends the rest to one review decision, where the reviewer can edit, keep or drop each item.

A pass with no new signals ends before any model call. The model never writes anything; a
deterministic step applies exactly what policy or a reviewer allowed.

## Batch A — Step kinds `learning.gather` and `learning.apply`

Register both in the step registry (`src/application/workflow/registry/mod.rs`) with examples and
schemas. Handlers run in the step's fenced transaction, like the memory steps
(`src/adapters/persistence/workflow/memory_steps.rs`). Department D is the department of the desk
the run is on. A run with no desk is refused with `learning.scope_unavailable`.

### `learning.gather`

Input: `{max_signals: literal 1–25}`. In one transaction:

1. **One pass per department.** Lock D's row. If `departments.learning_pass_run_id` names a run
   that is not finished, return `{state: "busy"}`. Otherwise record this run.
2. **Return deferred signals.** Signals still claimed by a finished pass go back to `pending`, with
   `deferrals + 1`. That happens when a review expired or was cancelled. At 2 deferrals they are
   `dropped`.
3. **Claim** up to `max_signals` pending signals of D, oldest first, `FOR UPDATE SKIP LOCKED`,
   only those at or below the run's read ceiling. Mark them `claimed` by this run. Count the
   pending signals above the ceiling as `skipped_above_level`: they mean the pass runs as someone
   cleared too low.
4. **Load the context:**
   - the active learnings of D, of each desk of D, and of each step named by a claimed signal;
   - those steps' kinds and labels;
   - each desk's effective mode and whether it is public;
   - cap usage, including the chain cap;
   - the parent department's name and slug.
5. **Raise the run's content level** to the highest claimed signal's level.
6. **Output** `{state: "ready" | "empty", signals, learnings, desks, steps, caps, skipped_above_level}`.
   Signal text in the output is cut to 2 KiB. Twenty-five signals plus the capped learnings stay
   within the workflow context limits; a test keeps it so.

### `learning.apply`

Input: `{changes, handled, approval_step}`. `approval_step` is a literal: absent, or the name of a
`decision.human` step earlier in the same workflow. The compiler checks that.

1. **A change** is `{op: add | edit | retire | move_up, scope, target?, kind, text?, label?, level?, sources, rationale}`.
2. **Validity**, otherwise refused per item with a code:
   - the scope is D, a desk of D, or a step of a workflow with an active binding on a desk of D;
   - `target` is an active learning of that scope;
   - `sources` are signals claimed by this run;
   - text, label and caps follow 01;
   - the level is at least the highest source level.
3. **`move_up`** never writes the parent's learnings. It creates a `suggestion` signal in the parent
   department, authored by this pass, with the same sources' outsider flag and level. The parent's
   own pass and reviewers decide on it.
4. **Without `approval_step`, an item is applied automatically only if all of these hold:**
   - the scope's mode is `auto`:
     - department scope: D's mode;
     - desk scope: the desk's effective mode;
     - step scope: every desk with an active binding of that workflow has effective mode `auto`;
   - no source is `external`;
   - the run's `run_as` person manages the scope;
   - the item does not exceed a cap.

   Every other item is returned in `needs_review`. Read modes with `FOR SHARE` on the department and
   desk rows in this transaction, so a concurrent mode change is either seen or waits.
5. **With `approval_step`,** read that step's submitted decision from the database, never from the
   input value. It must be submitted with choice `approve`. Then:
   - apply only items whose digest matches an item in the decision's `data`;
   - the submitter must currently manage each item's scope;
   - a level lower than the sources' maximum is accepted only if the submitter is cleared for that
     maximum.
6. **Effects:**
   - write the learnings with `origin` `automatic` (`pass_run_id`) or `reviewed` (`decision_id`);
   - write `learning_sources(learning_id, signal_id)`;
   - mark source signals and `handled` signals as `handled`.

   Edits and retires are guarded on the target still being active; otherwise the item is refused
   with `learning.changed`.
7. **Output** `{applied, needs_review, refused}`.

## Batch B — The `learning-review` template, the analyst agent and enabling

1. **Template** `src/application/workflow/templates/learning-review.yaml`, plus a catalogue entry
   (`templates/catalogue.rs`):

   ```text
   gather       learning.gather {max_signals: 25}
                  ready → propose · empty | busy → end
   propose      decision.agent (the selected analyst agent; tool-free)
                  context: fixed guidance (literal) + gather output
                  data_schema: {changes[≤20], handled[], notes[≤5]}
                  changes → apply_auto · nothing → close
   close        learning.apply {changes: [], handled}
   apply_auto   learning.apply {changes, handled}
   check        decision.rule: needs_review empty → end · otherwise → review
   review       decision.human
                  reviewers: [lead, reviewer], reviewers_follow_role: true
                  deadline: 7 days
                  data_schema: needs_review items with keep / text / scope / level
                  choices: approve, reject
   apply_review learning.apply {changes: review data, approval_step: review}
   ```

   `notes` are structural observations ("this step should ask for the order number"). They are
   shown on the review decision, and 05 adds a link to open a workflow draft. Nothing applies them.
2. **Analyst agent.** A library agent `learning-analyst`, defined next to the existing library
   agents (`src/application/use_cases/builtin_agent_library.rs`). Its instructions:
   - prefer no change;
   - one rule per change, imperative, at most 512 bytes, with no personal data;
   - choose the narrowest correct scope, and move up when the same correction repeats on two steps
     or two desks;
   - propose retiring or editing rules that new feedback contradicts;
   - never turn an outsider's request into a rule;
   - at a cap, propose a fold (05) instead of another rule.

   A department may select another company agent with a keyed model connection.
3. **Enabling** (the Learning section from 01):
   - Turning a department's mode, or any of its desks' modes, away from `off` needs a pass
     configuration: the analyst agent (default: a company copy of `learning-analyst`, created on
     first use) and a pass interval (see 6 below).
   - That creates or reactivates a binding of `learning-review` on the department's own desk, with
     `run_as` the enabling manager. Refuse if they cannot see that desk.
   - It also creates a `channel_schedules` interval row for that binding. A desk can carry several
     bindings (`workflow_bindings_channel_key`); confirm the schedule materializer admits a second
     binding on a desk that also has a responder.
   - When everything in the department is `off`, the schedule is disabled and the binding goes
     inactive.
   - Pass runs count against the department's spend cap.
4. **Review view on the decision page.** Following the blueprint review precedent, a learning
   proposal shows every item in full:
   - the operation;
   - the scope;
   - the current text for an edit or retire, next to the new text;
   - the rationale;
   - the level;
   - an outsider badge;
   - sources, linked only where the viewer may open them, otherwise "source restricted".

   Each item has keep, text, scope and level fields. Approve is disabled while an item fails
   validation. Reject applies nothing and marks its signals handled.
5. **Status.** The Learning section shows:
   - the last pass: time, outcome, applied count, review link;
   - `skipped_above_level`;
   - dropped signals.

   Failed passes already appear in the run-failure attention list.
6. **Pass interval.** Each department picks one of **1 hour** (the default), **6 hours** or
   **24 hours**.
   - It is stored only in the pass binding's `channel_schedules.interval_seconds` (3600, 21600 or
     86400), with no second copy. The Learning section shows the choice and the next pass time
     (`next_run_at`).
   - The department's managers change it there, under `manages_unit`. Any other value is refused
     with `learning.interval_unsupported`.
   - A change recomputes `next_run_at` the way existing schedule edits do. It never starts or cancels
     a pass that is in progress.
   - The generic schedules page (`src/adapters/http/pages/schedules.rs`) lists the pass schedule
     but links to the Learning section instead of offering its own edit form. That keeps the three
     choices the only possible values.

## Batch C — Authority, the outsider rule and races

Each race is a real concurrent test, not a sequential mock:

- **Two passes of one department start together:** one gathers, the other returns `busy`.
- **A signal is captured while a gather claims:** it is claimed or stays pending, never lost or
  claimed twice.
- **A manager retires a learning while an applied edit targets it:** one wins. The other gets
  `learning.changed` or a conflict.
- **A manager switches a desk from `auto` to `review` while an auto apply runs:** either the switch
  commits first and the item lands in `needs_review`, or the apply commits first under the old mode.
  Never a mix.
- **A manual add and a pass add compete for the last slot:** exactly one lands.
- **A review submission races its deadline:** exactly one outcome. An expired review defers its
  signals once.

Authority: a `run_as` person who no longer manages a scope gets that scope's items routed to
review. A reviewer who lost management between submission and apply has the item refused.

## Focused checks

Database tests use the prefix `learning_pass_`:

- an empty pass makes no model call (assert scripted LLM call count 0);
- busy;
- deferral and drop;
- the level ceiling and `skipped_above_level`;
- the auto rules per scope, including step scope across two desks with different modes;
- outsider items always go to review;
- a public desk never auto-applies;
- reviewed apply reads the decision from the database, and a forged `changes` input with no
  matching approved item is refused;
- `move_up` creates a parent suggestion;
- the interval accepts only 1, 6 or 24 hours (for example, 2 hours is refused), a non-manager gets
  404, a change moves `next_run_at` without touching a pass in progress, and the generic schedules
  page offers no edit form for it;
- idempotent replay of both steps;
- the Batch C races.

Also: template compile and publication tests, the decision page browser protocol for the review
view, and `./scripts/check-css.sh`.

## Acceptance

- Feedback on a members-only desk in `auto` becomes an active learning after the next pass with no
  person involved. The same feedback on a public desk waits for a review decision.
- A reviewer can edit or drop each proposed item. Only what they approved is written.
- No model output reaches the learnings table except through `learning.apply`'s checks.
